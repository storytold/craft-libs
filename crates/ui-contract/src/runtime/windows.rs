//! `WindowHost`: the one multi-window driver. It owns `ShellInfo`, refreshes each viewport's `WindowInfo`, releases
//! a press after an OS resize (H4), raises a modal's window for a blocked press (H5), opens viewport mounts, keeps
//! window placement in `craft_window::restore::Store`, routes a root close through the platform quit from the app's
//! `logic`, and maps pointers to desktop space for drags that cross windows.

use crate::runtime::cursor;
use crate::runtime::egui::input::{self as raw_input, RawInput};
use crate::runtime::egui::{injected, pass, repaint, root, viewports};
use crate::runtime::frame::PerViewport;
use crate::runtime::ime;
use crate::runtime::memory::{self, MemoryStage};
use crate::runtime::overlay;
use crate::runtime::pass_state;
use crate::runtime::pending::{self, Job, Pending};
use crate::style::AppIconArt;
use craft_behavior::{Cursor, CursorIcon, CursorPriority};
use craft_host::target::{Backend, Caps, EdgeInsets, Os, ShellInfo, WindowChrome, WindowKind, WindowState};
use craft_window::desktop::Desktop;
use craft_window::native::{Corners, NativeWindow};
use craft_window::policy::{Captions, Decision, Frame, LayoutWatch};
use craft_window::restore::Store;
use craft_window::system::{HeldButtons, WindowSystem};
use egui::{Context, Id, Pos2, Rect, Vec2, ViewportId};
use std::convert::Infallible;
use std::sync::{Arc, Mutex};

pub use crate::runtime::egui::injected::{InjectedPointer, Released};
pub use crate::runtime::egui::screenshot::{ScreenshotError, ScreenshotFacts, ScreenshotSlot};

mod band;
mod hit;
mod host;
pub(crate) mod lift;
mod mark_window;
mod native;
mod placement;
mod shell;
mod spec;
mod stacking;
mod viewport;

pub use band::{OnMoveBand, band_keeps_arrow, band_stands, follow_band};
pub(crate) use band::{answered_by_platform, band_stands_in};
pub(crate) use hit::band_double_at;
pub use hit::{CaptionRegions, HitSink, ResizeEdge, WindowHit};
pub(crate) use hit::{hit_sink_installed, note_exclusive};
use hit::{publish_regions, replay_caption_events};
pub(crate) use host::{
    DesktopPoint, WindowPlace, clear_source_pointer, end_tracked_move, note_let_go, note_moved_pointer, note_source_pointer, note_tracked_pointer,
    system_point, system_pointer, system_primary_held, take_let_go,
};
pub use host::{KeyEquivalent, WindowFacts, WindowHost};
#[cfg(feature = "testing")]
pub(crate) use lift::has_lift_state;
pub(crate) use lift::{
    LiftOpen, LiftedButtons, begin_liftable, finish_lifted_input, keep_lifted_paint, lift_drop_mark, lift_layer, lifted_input, mark_is_lifted,
    shows_mark, shows_mark_of,
};
pub(crate) use mark_window::takes_lines;
#[doc(hidden)]
pub use native::note_x11_root;
#[cfg(windows)]
#[doc(hidden)]
pub use native::route_root;
#[cfg(feature = "testing")]
pub(crate) use native::script_x11_root;
pub use native::{WindowAction, act, double_click_action};
pub use placement::StandardRestart;
use placement::record_placement;
pub(crate) use shell::base_shell;
#[doc(hidden)]
pub use shell::os_of;
#[doc(hidden)]
pub use shell::shell_of;
#[cfg(feature = "testing")]
pub(crate) use shell::{has_machine_shell, set_chrome, set_machine_shell, set_os};
use shell::{refresh, window_info};
use spec::{AppState, chrome_of};
pub use spec::{WindowLevel, WindowSpec};
#[cfg(feature = "testing")]
pub(crate) use stacking::corrected as corrected_order;
pub(crate) use viewport::{
    PopupOpen, SizeOwner, ViewportOpen, close_popup, keep_focus_in_opener, place_popup, popup_opener, show_popup, show_viewport, take_close_request,
    unplaced,
};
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

/// How long, in seconds, the app is not away after a popup window that had the OS focus, or a submenu's that was taking
/// it, closed and handed it back to the window it was opened from: the OS takes the focus from the closed window at once
/// and gives it to the opener only once it ran the request, a frame or more later.
const FOCUS_HANDOFF_WAIT: f64 = 0.5;

/// How long, in seconds, the popup window of a list that leaves the focus on its opener waits for the press that gave it
/// the OS focus before it hands the focus back ([`keep_focus_in_opener`]).
const FOCUS_PRESS_WAIT: f64 = 0.1;

/// Seconds between the root passes that decide a focus return again while a minimized window hides the window it goes to
/// ([`viewport::settle_focus_returns`]).
const FOCUS_RETURN_POLL_SECONDS: f64 = 0.1;

/// How long, in seconds, a window the app hid can still report the focus it had: X11 sends the focus loss later.
const HIDDEN_FOCUS_WAIT: f64 = 1.0;

/// Seconds between activity polls while a palette or lifted layer is topmost, or while the system reports an app
/// inactive with a window that still reports focus and with a shown palette, or a dialog's raise, a modal's restore or
/// focus, or a lifted window's focus that waits for the app to be active ([`follow_activity`]).
const ACTIVE_POLL_SECONDS: f64 = 2.0;

/// A preferred window refused by the host. Its dialog may close before the fallback layer can draw.
struct FailedWindow {
    id: Id,
    owner: Option<(ViewportId, Id)>,
    shown: u64,
}

/// Install-time inputs and the cross-window records of one context.
#[derive(Default)]
pub(crate) struct Shared {
    /// The opacity requests since the last [`take_sent`], for trials: the platform applies them out of reach.
    #[cfg(feature = "testing")]
    sent: Vec<(ViewportId, WindowAction)>,
    /// The windows put in front on macOS since the last [`take_fronted`], for trials: AppKit does it, by no command.
    #[cfg(feature = "testing")]
    fronted: Vec<ViewportId>,
    shell: Option<ShellInfo>,
    /// The shell is the machine's own, as the testing fixtures install it, and no trial set an OS on it since.
    #[cfg(feature = "testing")]
    machine_shell: bool,
    /// The app id from `InstallSpec::app_id`, which every OS window carries; empty when the app set none.
    app_id: String,
    /// The app's icon as the root's theme shows it ([`follow_app_icon`]).
    app_icon: Option<Arc<AppIconArt>>,
    /// Its window icon, which every OS window carries; `None` on macOS, where the bundle's icon stays. It stays the
    /// last icon's while [`app_icon`](Self::app_icon)'s is being made.
    window_icon: Option<Arc<egui::IconData>>,
    /// Whether `app_icon`'s window icon is still being made on the context's jobs.
    window_icon_due: bool,
    system: Option<Arc<dyn WindowSystem>>,
    store: Option<Arc<Mutex<Store>>>,
    standard_restart: placement::RootStandardRestart,
    /// The system pointer read in `set_input`.
    system_pointer: Option<Pos2>,
    /// The same reading in physical desktop pixels, when the platform has them.
    system_pointer_pixels: Option<Pos2>,
    /// The mouse buttons and the command modifier as the system told them in `set_input`; `None` where it does not.
    system_buttons: Option<HeldButtons>,
    system_command: Option<bool>,
    /// Whether the app is active as the system told it in `set_input`; `None` where it does not.
    system_active: Option<bool>,
    /// How often `set_input` has asked the system whether the app is active.
    activity_reports: u64,
    /// The interface zoom in `set_input`, which the root's input measured its window at: a zoom change the pass applies
    /// comes after that measurement.
    input_zoom: Option<f32>,
    /// The window the OS moves for a drag it was handed where the platform tracks such moves
    /// ([`Caps::OS_MOVES_TRACKED`]), until the move ends.
    tracked_move: Option<ViewportId>,
    /// The pointer of the viewport a drag started in, on the desktop, for platforms that tell no system pointer.
    source_pointer: Option<host::DesktopPoint>,
    /// Containers whose viewport the OS asked to close in this root frame.
    close_requests: Vec<Id>,
    /// Preferred windows that failed to open, with the root frame their fallback was last shown in.
    failed_windows: Vec<FailedWindow>,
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
    /// Whether the root window lies over the desktop as a see-through layer ([`WindowHost::set_root_over_desktop`]).
    over_desktop: bool,
    /// Where the root window last lay over the desktop, in desktop points at interface zoom 1, until the OS reports it
    /// somewhere else as a window again.
    over_desktop_at: Option<Rect>,
    layouts: Option<LayoutWatch>,
    /// The desktop the installed frame decision was made for (`Decision::desktop`); `None` without a decision.
    desktop: Option<Desktop>,
    /// Whether the root window had focus in the last root pass.
    root_focused: bool,
    /// Whether any window had focus in the last root pass.
    app_focused: bool,
    /// The app's state as the last root frame's windows reported it, which its palettes follow.
    app: AppState,
    /// The windows [`show_viewport`] showed in this root frame: with the root's, the app's windows. [`follow_activity`]
    /// takes them at the end of the root pass, inside which every child window's pass ran.
    shown: Vec<ViewportId>,
    /// The immediate viewports in this root pass and the viewports that showed them, in the order their first passes
    /// began. A viewport that runs again drops the ones its previous run showed, and the ones opened from those; the
    /// others stay. [`follow_activity`] takes the list at the end of the root pass. A deferred viewport runs its passes
    /// outside the root's, and a change of its focus starts no root pass that would follow it.
    immediate: Vec<(ViewportId, ViewportId)>,
    /// `shown` and `immediate` as they counted at the end of the last root pass ([`keep_left_out`]).
    kept: (Vec<ViewportId>, Vec<(ViewportId, ViewportId)>),
    /// The windows of `kept` that the last root pass did not show, when egui discarded that pass.
    left_out: Vec<ViewportId>,
    /// What the end of a root pass that left windows out takes for closed with them, until the pass's output tells whether
    /// egui discards the pass ([`take_back_left_out`]).
    before_end: Option<BeforeEnd>,
    /// The open tool windows and their owners, in mount order.
    tool_windows: Vec<(ViewportId, ViewportId)>,
    /// Whether a document window showed in the last root frame: it is how a windowless root knows its last one went.
    had_documents: bool,
    /// Whether a windowless root still has to be asked to close for its last document window: a modal layer holds it.
    end_pending: bool,
    /// Whether a windowless root's pass that just ended showed a document window, and whether a modal layer blocks the
    /// root's close, until the pass's output is there ([`closes_after_last_document`]).
    ended_pass: Option<(bool, bool)>,
    /// The palette windows that stood lowered under an app-modal layer in this frame.
    lowered: Vec<ViewportId>,
    /// The palette windows that stood lowered in the last frame.
    stood_lowered: Vec<ViewportId>,
    /// Whether one came to stand so in this frame: it was lowered, opened or shown again.
    lowered_anew: bool,
    /// Where the raise of the modal's window above the palettes it lowered stands.
    raise: Raise,
    /// The earliest pass time when the modal's window can take the keyboard from a window it blocks. The decision waits
    /// while a native dialog holds the input or the system reports the app inactive ([`focus_modal`]).
    modal_focus: Option<f64>,
    /// The modal's window and the root frame that requested restoration of its minimized Windows owners. Restoration
    /// waits until the app has focus, no native dialog holds the input, and the system no longer reports the app inactive.
    /// The same modal must still be on top.
    modal_restore: Option<(ViewportId, u64)>,
    /// The frame when the last root pass's top modal opened.
    modal_opened: Option<u64>,
    /// The root window's X11 window, which owns the floating document windows there.
    x11_root: Option<native::OnX11>,
    /// The app-modal and popup layers the root window showed in the last root pass, which the palette windows yield to
    /// ([`PalettesYield`]).
    palettes_yield: PalettesYield,
    /// Inline popups in Windows document windows, in desktop coordinates.
    document_popups: Vec<(ViewportId, Vec<Rect>)>,
    /// The windows whose app-modal layers leave the palettes they own on Windows shown, each with the desktop rects of
    /// those layers that show in no window above the palettes ([`follow_inline_modals`]).
    inline_modals: Vec<(ViewportId, Vec<Rect>)>,
    /// The windows that show app-modal layers, each with the desktop rects of those that show in the window itself, which
    /// a document window over one makes way for ([`follow_modal_places`]).
    modal_places: Vec<(ViewportId, Vec<Rect>)>,
    /// The layers shown in windows above the palettes ([`lift_layer`]).
    lifts: lift::Lifts,
    /// The window that shows the drop mark above the palettes on Windows and X11 ([`mark_window::settle`]).
    mark_window: mark_window::MarkWindow,
    /// The popup windows of the palettes and the windows shown from inside them, back to front, each with the root frame
    /// it last came forward in ([`viewport::stack_popups`]).
    popup_stack: Vec<(ViewportId, u64)>,
    /// While a drag can cross windows and the window system tells its own order: the app's windows from the one at the back
    /// to the one in front, in that order ([`stacking::read_system`]). It counts over the app's own order below.
    told_order: Option<Vec<ViewportId>>,
    /// The app's windows from the one that came to the front longest ago to the one that came last ([`restacked`]): the
    /// stacking order of overlapping windows. A window comes to the front with a press or the focus, and as it opens, is
    /// shown again or takes a level.
    stacking: Vec<ViewportId>,
    /// The windows [`WindowAction::Raise`] or a change of their level brought in front of the others at their level since a
    /// window last took the focus, the last one raised at the end ([`note_raised`]). While there are any, `stacking` places
    /// the focused window too.
    raised: Vec<Raised>,
    /// The windows sent behind the others at their level ([`note_sunk`]), the last one at the end, each with when that was.
    /// The focus alone does not bring one to the front; the user does, and so does a raise. `stacking` holds none of them.
    sunk: Vec<(ViewportId, SentAt)>,
    /// The windows that had the focus in the last root pass or took it outside the root's passes since, each with the count
    /// of its moves and its returns of the focus that are taken into account ([`Record::user_moves`]).
    had_focus: Vec<(ViewportId, u64)>,
    /// The windows that receive a press, with its button, root frame and root pass, in this root frame and the last. A
    /// primary press that a menu of the window absorbed is one of them.
    presses: Vec<Press>,
    /// The presses of this root frame and the last in windows that a modal in another window blocks. They reach no window
    /// and bring none forward; they close the menus inside the modal ([`note_blocked_presses`]). None is left once another
    /// modal is on top.
    blocked_presses: Vec<Press>,
    /// The pass time until which a closed popup window's focus is on its way to the window it was opened from
    /// ([`FOCUS_HANDOFF_WAIT`]), with that window when its report of the focus ends the wait. It does not when the popup
    /// window had not reported the focus itself: the opener's report can be older than the loss to the popup window.
    focus_handoff: Option<(Option<ViewportId>, f64)>,
    /// The windows whose popup windows closed before the end of the root pass could settle where the focus goes
    /// ([`viewport::settle_owed_focus`]), each with its popup window if that one reported the focus: it closed while the
    /// system reported the app inactive, after that many reports ([`Shared::activity_reports`]). The focus was still on its
    /// way to one that did not.
    focus_owed: Vec<(ViewportId, Option<(ViewportId, u64)>)>,
    /// The popup windows that opened to take the OS focus, each with the pass time until which the focus may still be
    /// moving between it and its opener ([`FOCUS_HANDOFF_WAIT`]); each is dropped once its window closes or is no longer
    /// shown, or its wait is over. A focus the window reports does not end the wait: the window can lose it again. The
    /// flag tells whether it reported one.
    focus_opening: Vec<(ViewportId, f64, bool)>,
    /// The windows a palette shown again hands the focus back to, each with that palette and the pass time until which
    /// the focus is on its way ([`FOCUS_HANDOFF_WAIT`]); each is dropped once its window reports the focus, closes or
    /// is no longer shown, a third window has the focus, the user moves the focus, or its wait is over.
    focus_returning: Vec<(ViewportId, ViewportId, f64)>,
    /// The focus returns decided before the window that gets the focus back ran its pass in the frame: each window,
    /// with the palette that gives the focus back and the pass time until which it may, takes the focus in its own pass
    /// unless that pass sees it minimized.
    focus_return_pending: Vec<(ViewportId, ViewportId, f64)>,
}

impl Shared {
    /// Takes over the stacking order. A window in it came to the front, alone or with the one it belongs to.
    fn set_stacking(&mut self, stacking: Vec<ViewportId>) {
        self.sunk.retain(|(window, _)| !stacking.contains(window));
        self.stacking = stacking;
    }

    /// Drops `window` and the windows opened from inside it from `kept`: they closed, also in a pass that egui discards.
    fn forget_kept(&mut self, window: ViewportId) {
        let (shown, immediate) = &mut self.kept;
        let mut closed = vec![window];
        while let Some(window) = closed.pop() {
            shown.retain(|id| *id != window);
            immediate.retain(|(id, _)| *id != window);
            closed.extend(immediate.extract_if(.., |(_, opener)| *opener == window).map(|(id, _)| id));
        }
    }
}

/// A press: the window it came in, its button, and the root frame and root pass it came in.
type Press = (ViewportId, egui::PointerButton, (u64, u64));

/// The state of [`Shared`] before the end of a root pass that left windows out, each value the one in the field of its
/// name ([`take_back_left_out`]).
struct BeforeEnd {
    /// The windows of `kept` that the pass did not show.
    left_out: (Vec<ViewportId>, Vec<(ViewportId, ViewportId)>),
    app: AppState,
    app_focused: bool,
    stacking: Vec<ViewportId>,
    raised: Vec<Raised>,
    sunk: Vec<(ViewportId, SentAt)>,
    had_focus: Vec<(ViewportId, u64)>,
    focus_opening: Vec<(ViewportId, f64, bool)>,
    popup_stack: Vec<(ViewportId, u64)>,
    raise: Raise,
    lowered_anew: bool,
    modal_focus: Option<f64>,
    modal_restore: Option<(ViewportId, u64)>,
    modal_opened: Option<u64>,
    blocked_presses: Vec<Press>,
}

/// A window raised without the focus.
#[derive(Clone, Copy, PartialEq)]
struct Raised {
    window: ViewportId,
    /// The level it was raised at: once it takes another, the raise no longer tells its place.
    level: egui::WindowLevel,
    at: SentAt,
}

/// When a window was raised or sent back.
#[derive(Clone, Copy, PartialEq)]
struct SentAt {
    /// In the root frame that runs, so after the focus that the frame's input reports.
    fresh: bool,
    /// The count of frames, a deferred window's own included ([`frame::outermost_frames`](crate::runtime::frame)).
    frame: u64,
}

impl SentAt {
    fn now(ctx: &Context) -> Self {
        Self { fresh: true, frame: crate::runtime::frame::outermost_frames(ctx) }
    }
}

/// Where a window lies, in its own points.
#[derive(Clone, Copy)]
struct FocusedAt {
    /// Its content.
    inner: Rect,
    /// The top-left corner of its frame, where the platform tells it.
    corner: Option<Pos2>,
    /// Units of the desktop the app's windows share per point ([`host::desktop_scale_of`]), with the interface zoom.
    scale: f32,
    /// The interface zoom alone.
    zoom: f32,
    /// Whether the window keeps its bottom-left corner when it gets a size, as AppKit does, and not its top-left one.
    keeps_foot: bool,
}

impl FocusedAt {
    /// The width, in points, of the border Windows has around a window: a maximized window's frame starts that far outside
    /// its display, and so does the frame of one snapped to the display's edge, which reports itself as an ordinary window.
    const BORDER: f32 = 8.0;

    /// How far, in desktop units, a window can come to lie from where it was sent: a pixel's rounding each way.
    const SLACK: f32 = 1.5;

    /// The floating-point tolerance for corners, sizes, and distances in desktop units.
    const SAME: f32 = 0.1;

    /// Where `viewport`'s window last reported itself.
    fn of(ctx: &Context, viewport: ViewportId) -> Option<Self> {
        let facts = PerViewport::<Record>::with_existing(ctx, viewport, |record| record.facts).flatten()?;
        let inner = facts.inner?;
        let zoom = facts.zoom.unwrap_or_else(|| ctx.zoom_factor());
        let scale = host::desktop_scale_of(ctx, &facts) * zoom;
        Some(Self { inner, corner: facts.outer.map(|outer| outer.min), scale, zoom, keeps_foot: os_of(ctx) == Os::Mac })
    }

    /// The same place in the window's points at the interface zoom `zoom`.
    fn at_zoom(self, zoom: f32) -> Self {
        if (self.zoom - zoom).abs() <= f32::EPSILON {
            return self;
        }
        let by = self.zoom / zoom;
        Self {
            inner: Rect::from_min_size(self.inner.min * by, self.inner.size() * by),
            corner: self.corner.map(|corner| corner * by),
            scale: self.scale / by,
            zoom,
            ..self
        }
    }

    /// Whether the window was moved or resized since `before`. A change of its scale alone changes its rects in points
    /// and the size of its content and title bar on the desktop, but leaves the corner of its frame where it was, a
    /// maximized window's but for its border: across such a change only that corner tells a move. Across a change of the
    /// interface zoom nothing does: the rects can still be the ones measured at the zoom before it.
    fn moved(self, before: Self) -> bool {
        if (self.zoom - before.zoom).abs() > f32::EPSILON {
            return false;
        }
        let rescaled = (self.scale - before.scale).abs();
        if rescaled > f32::EPSILON {
            let slack = Self::BORDER * rescaled + 1.0;
            let corners = self.corner.zip(before.corner);
            return corners.is_some_and(|(now, then)| (now * self.scale - then * before.scale).abs().max_elem() > slack);
        }
        let by = (self.inner.min - before.inner.min).length().max((self.inner.max - before.inner.max).length());
        by * self.scale > 0.5
    }

    /// Whether the corner and size stayed or reached a sent place, with at least one reaching a sent place. One that has not
    /// changed reached none, also where it lies near one: it can still come there.
    /// Drops each reached place and those sent before it. After any other move or resize, at `at` seconds, a corner or size
    /// that stayed can still come to the places it was sent to, for [`SentPlaces::SETTLE_WAIT`].
    fn follows(self, before: Self, sent: &mut SentPlaces, at: f64) -> bool {
        let near = |by: Vec2| by.abs().max_elem() <= Self::SLACK;
        let corner_by = match self.corner.zip(before.corner) {
            Some((now, then)) => now * self.scale - then * before.scale,
            None => self.inner.min * self.scale - before.inner.min * before.scale,
        };
        // AppKit keeps the bottom-left corner of a window it gives a size, so the frame's top edge moves.
        let foot_stayed = near(self.inner.left_bottom() * self.scale - before.inner.left_bottom() * before.scale);
        // A window that comes to a display of another scale keeps its size in points.
        let size_stayed = (self.scale - before.scale).abs() > f32::EPSILON || self.has_size(before.inner.size() * before.scale, Self::SLACK);
        // On a display of another scale the title bar has another height, so the content can stay while the frame moves.
        let content_by = self.inner.min * self.scale - before.inner.min * before.scale;
        let corner_changed = corner_by.abs().max(content_by.abs()).max_elem() > Self::SAME;
        let size_changed = !self.has_size(before.inner.size() * before.scale, Self::SAME);
        // A sent size is reached for certain when both outcomes are in range. Otherwise use the oldest size with an outcome in range.
        let certain = Self::nearest_sent(&sent.sizes, |sizes| {
            let [first, second] = sizes.to.map(|size| (self.inner.size() * self.scale - size).abs().max_elem());
            first.max(second)
        });
        let to_size = certain.or_else(|| sent.sizes.iter().position(|sent| sent.to.iter().any(|size| self.has_size(*size, Self::SLACK))));
        let to_size = to_size.filter(|_| size_changed);
        // A window whose bottom-left corner stayed was only sized, and can still come to the corner.
        let sized_there = || {
            let size = to_size.filter(|_| self.keeps_foot && !foot_stayed).and_then(|at| sent.sizes.get(at))?;
            self.corner_before_size(before, sent, size)
        };
        let to_corner = self.corner.filter(|_| corner_changed).and_then(|at| {
            let at = at * self.scale;
            Self::nearest_sent(&sent.corners, |corner| (at - corner.to).abs().max_elem()).or_else(sized_there)
        });
        let corner_stayed = near(corner_by);
        let corner_follows = corner_stayed || to_corner.is_some() || (to_size.is_some() && foot_stayed);
        let follows = corner_follows && (size_stayed || to_size.is_some()) && (to_corner.is_some() || to_size.is_some());
        if follows {
            sent.corners.drain(..to_corner.map_or(0, |at| at + 1));
            sent.sizes.drain(..to_size.map_or(0, |at| at + 1));
        } else {
            let until = at + SentPlaces::SETTLE_WAIT;
            Sent::after_user(&mut sent.corners, corner_stayed, to_corner, until);
            Sent::after_user(&mut sent.sizes, size_stayed, to_size, until);
        }
        follows
    }

    /// The sent corner the window came to before it got `size`, where AppKit kept the bottom-left corner it had there: its
    /// top edge then lies off that corner by what the size changed of its height. A corner sent after the size is none.
    fn corner_before_size(self, before: Self, sent: &SentPlaces, size: &Sent<[Vec2; 2]>) -> Option<usize> {
        let (at, height) = (self.corner? * self.scale, self.inner.height() * self.scale);
        Self::nearest_sent(&sent.corners, |corner| {
            if corner.order > size.order {
                return f32::INFINITY;
            }
            // The height the window had at the corner is the one of the last size sent before it.
            let sized = sent.sizes.iter().rfind(|sized| sized.order < corner.order && !sized.if_refused);
            let heights = sized.map_or([before.inner.height() * before.scale; 2], |sized| sized.to.map(|size| size.y));
            let [first, second] = heights.map(|had| (at - Vec2::new(0.0, had - height) - corner.to).abs().max_elem());
            first.min(second)
        })
    }

    /// The last sent place within `SLACK` whose distance is within `SAME` of the nearest distance.
    fn nearest_sent<T>(places: &[Sent<T>], distance: impl Fn(&Sent<T>) -> f32) -> Option<usize> {
        let mut distances = places.iter().map(&distance);
        let nearest = distances.clone().filter(|&distance| distance <= Self::SLACK).min_by(f32::total_cmp)?;
        let limit = (nearest + Self::SAME).min(Self::SLACK);
        distances.rposition(|distance| distance <= limit)
    }

    /// Whether the corner of the window's frame lies within `tolerance` of `corner`, in desktop units.
    fn lies_at(self, corner: Pos2, tolerance: f32) -> bool {
        self.corner.is_some_and(|at| (at * self.scale - corner).abs().max_elem() <= tolerance)
    }

    /// Whether the size of the window's content is within `tolerance` of `size`, in desktop units.
    fn has_size(self, size: Vec2, tolerance: f32) -> bool {
        (self.inner.size() * self.scale - size).abs().max_elem() <= tolerance
    }

    /// Whether a step that changed how far a window is from a sent place, both in desktop units, from `before` to `now` can
    /// be the app's: it ends within `SLACK` of the place and no farther from it.
    fn nears(before: Vec2, now: Vec2) -> bool {
        now.abs().max_elem() <= Self::SLACK && now.length() <= before.length()
    }

    /// Whether the step from `last` to this place can be the one to the sent `size` ([`FocusedAt::nears`]).
    fn nears_size(self, last: Self, size: Vec2) -> bool {
        Self::nears(last.inner.size() * last.scale - size, self.inner.size() * self.scale - size)
    }

    /// This place, from which the next move is measured, after a step from `last` to `now` that is too small to count as a
    /// move. It takes over the part of the step that brought the window to a place in `sent`. The rest is the user's and adds
    /// up with later steps. All three places have the same scale.
    fn after_small_step(self, last: Self, now: Self, sent: &SentPlaces) -> Self {
        let nears_corner = |(before, now): &(Pos2, Pos2)| {
            let mut corners = sent.corners.iter().map(|sent| sent.to);
            corners.any(|corner| Self::nears(*before * self.scale - corner, *now * self.scale - corner))
        };
        let app_moved = last.corner.zip(now.corner).filter(nears_corner);
        let app_sized = sent.sizes.iter().flat_map(|sent| &sent.to).any(|size| now.nears_size(last, *size));
        let size_by = if app_sized { now.inner.size() - last.inner.size() } else { Vec2::ZERO };
        let mut corner_by = app_moved.map_or(Vec2::ZERO, |(before, now)| now - before);
        // AppKit keeps the bottom-left corner of a window it gives a size, so the frame's top edge moves.
        let foot_stayed = ((now.inner.max.y - last.inner.max.y) * self.scale).abs() <= Self::SAME;
        if app_moved.is_none() && foot_stayed {
            corner_by.y -= size_by.y;
        }
        let inner = Rect::from_min_size(self.inner.min + corner_by, self.inner.size() + size_by);
        Self { inner, corner: self.corner.map(|corner| corner + corner_by), ..self }
    }
}

/// The time until which a window can still come to a place the app sent it to.
#[derive(Clone, Copy)]
struct Deadline {
    at: f64,
    from: WaitFrom,
}

/// What a [`Deadline`] counts from. A later one replaces an earlier one that has not passed, and none replaces one of its
/// own kind.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum WaitFrom {
    /// The window's first report since the app sent the place ([`SentPlaces::UNANSWERED_WAIT`]).
    Report,
    /// A report of a size that a limit may not have changed yet.
    NearLimit,
    /// A move or resize by the user, or by a limit.
    Change,
}

/// A corner or size the app sent a window to.
struct Sent<T> {
    to: T,
    /// Until when the window can still come there, once it reported its place after the app sent it: the window system may
    /// have refused the place.
    until: Option<Deadline>,
    /// Whether it is the size a limit gives a window that refused the last size sent ([`SentPlaces::add_if_refused`]).
    if_refused: bool,
    /// Which of the app's sendings it last came with ([`SentPlaces::sendings`]).
    sent_in: u64,
    /// Its place in the order of the corners and sizes the app sent the window, from when it was first sent.
    order: u64,
}

impl<T> Sent<T> {
    /// Keeps, until `until` at the latest, what the window can still come to after a move or resize by the user: every place
    /// when that left the corner or size as it was (`stayed`), else those sent after the one it `reached`.
    fn after_user(sent: &mut Vec<Self>, stayed: bool, reached: Option<usize>, until: f64) {
        if !stayed {
            sent.drain(..reached.map_or(sent.len(), |at| at + 1));
        }
        for sent in sent {
            sent.wait_until(until, WaitFrom::Change);
        }
    }

    /// Keeps the place until `at` at the latest, counted from `from`. One that has its time from there or later keeps it.
    fn wait_until(&mut self, at: f64, from: WaitFrom) {
        self.until = self.until.filter(|until| until.from >= from).or(Some(Deadline { at, from }));
    }

    /// Whether the window can still come there at `now`.
    fn is_awaited(&self, now: f64) -> bool {
        self.until.is_none_or(|until| now < until.at)
    }
}

impl Sent<[Vec2; 2]> {
    /// Whether it is the size a limit gives a window that refused another, and a window at `place` has it.
    fn is_limit_reached(&self, place: FocusedAt) -> bool {
        self.if_refused && self.to.iter().any(|size| place.has_size(*size, FocusedAt::SLACK))
    }

    /// Whether the window came to that size between its last place `last` and `place`. One that still has the size it had can
    /// lie as near before the limit reaches it.
    fn came_to_limit(&self, last: Option<FocusedAt>, place: FocusedAt) -> bool {
        let came = last.is_none_or(|last| {
            let resized = !place.has_size(last.inner.size() * last.scale, FocusedAt::SAME);
            resized && self.to.iter().any(|size| place.nears_size(last, *size))
        });
        self.is_limit_reached(place) && came
    }
}

/// Where the app sent a window that has not come there yet, oldest first, in units of the desktop the app's windows share.
#[derive(Default)]
struct SentPlaces {
    /// The top-left corners of its frame.
    corners: Vec<Sent<Pos2>>,
    /// The sizes of its content, each as the window system can give it ([`viewports::SentSize::of`]).
    sizes: Vec<Sent<[Vec2; 2]>>,
    /// The time of the first of the window's own passes since the last place was added that found it at the last of them.
    at_last_since: Option<f64>,
    /// How many times the app sent the window anything. What reaches the window together counts once.
    sendings: u64,
    /// How many corners and sizes were counted for [`Sent::order`].
    ordered: u64,
    /// What the window's builder added since the last commands to the window, with the frame it did in: the commands of that
    /// frame reach the window together with the builder ([`Record::note_commanded_places`]).
    from_builder: Option<(Added, u64)>,
}

/// Whether a corner and a size were added to a window's [`SentPlaces`].
#[derive(Clone, Copy)]
struct Added {
    corner: bool,
    size: bool,
}

impl SentPlaces {
    /// The most corners, and the most sizes, that are kept: a window reports a place a few frames after it is sent there.
    const MOST: usize = 16;

    /// How long, in seconds, a window that lies at the last place it was sent to can still report the ones before it. One
    /// sent away and back lies there both before it leaves and, where the window system ran the two at once, for good.
    const SETTLE_WAIT: f64 = 0.5;

    /// How long, in seconds, a window that nothing moved or resized since the app sent it to a place can still come there,
    /// from its first report after that. Longer than [`SentPlaces::SETTLE_WAIT`]: a slow window system answers late, and no
    /// other sign tells that it refused the place.
    const UNANSWERED_WAIT: f64 = 2.0;

    /// Adds a corner and a size. One that equals the last one sent is that one sent again: it starts no new wait
    /// ([`SentPlaces::settle`]), so an app that sends the same place in every frame does not keep the ones before it.
    /// `moved_last` tells that the window gets the corner after the size.
    fn add(&mut self, corner: Option<Pos2>, size: Option<[Vec2; 2]>, moved_last: bool) -> Added {
        let same_corners = |last: &Pos2, corner: &Pos2| (*corner - *last).abs().max_elem() <= FocusedAt::SAME;
        let first = self.ordered;
        self.ordered += 2;
        let (corner_at, size_at) = if moved_last { (first + 1, first) } else { (first, first + 1) };
        let new_corner = Self::add_to(&mut self.corners, corner, (self.sendings, corner_at), same_corners);
        let new_size = Self::add_to(&mut self.sizes, size, (self.sendings, size_at), Self::same_sizes);
        if new_corner || new_size {
            self.at_last_since = None;
        }
        Added { corner: new_corner, size: new_size }
    }

    /// Drops the places the window's builder `added` where commands that reach the window with it give it another: the
    /// window only passes them.
    fn drop_passed(&mut self, added: Added, corner: Option<Pos2>, size: Option<[Vec2; 2]>) {
        // The window can have come to one of them since.
        let sent_in = self.sendings;
        if added.corner && corner.is_some() && self.corners.last().is_some_and(|last| last.sent_in == sent_in) {
            self.corners.pop();
        }
        if added.size && size.is_some() && self.sizes.last().is_some_and(|last| last.sent_in == sent_in) {
            self.sizes.pop();
        }
    }

    /// Adds the size a limit gives a window that refused the last size sent. It goes before that size, which the window can
    /// still come to instead, or after it. One that is on its way already has its time again. Once the window came to it,
    /// the sizes left that were not sent after the limit have [`SentPlaces::SETTLE_WAIT`] to come.
    fn add_if_refused(&mut self, size: [Vec2; 2]) {
        if let Some(sent) = self.sizes.iter_mut().find(|sent| Self::same_sizes(&sent.to, &size)) {
            sent.until = None;
            sent.if_refused = true;
            sent.sent_in = self.sendings;
            return;
        }
        let sent = Sent { to: size, until: None, if_refused: true, sent_in: self.sendings, order: self.ordered };
        self.ordered += 1;
        self.sizes.insert(self.sizes.len().saturating_sub(1), sent);
        self.sizes.drain(..self.sizes.len().saturating_sub(Self::MOST));
        self.at_last_since = None;
    }

    /// When a window came from `last` to `place`, and so to the size a limit gives it if it refused another, gives that size
    /// and those not sent after the limit [`SentPlaces::SETTLE_WAIT`] from `at` to come. The step to that size can be too
    /// small to count as a resize. A window that lies near that size without a step may keep the size it has for good, as the
    /// window system rounds the limit, or the limit has yet to reach it: the sizes sent before the limit have that time then
    /// too, and again once the limit resizes the window.
    fn wait_after_limit(&mut self, last: Option<FocusedAt>, place: FocusedAt, at: f64) {
        let until = at + Self::SETTLE_WAIT;
        let sent_in = |size: &Sent<[Vec2; 2]>| size.sent_in;
        if let Some(limited_in) = self.sizes.iter().filter(|size| size.came_to_limit(last, place)).map(sent_in).max() {
            for size in self.sizes.iter_mut().filter(|size| size.sent_in <= limited_in) {
                size.wait_until(until, WaitFrom::Change);
            }
        } else if let Some(limited_in) = self.sizes.iter().filter(|size| size.is_limit_reached(place)).map(sent_in).max() {
            for size in self.sizes.iter_mut().filter(|size| size.sent_in <= limited_in && !size.if_refused) {
                size.wait_until(until, WaitFrom::NearLimit);
            }
        }
    }

    /// Gives the places without a deadline [`SentPlaces::UNANSWERED_WAIT`] to come, from a report at `at` that finds the
    /// window at `place`. A report without the corner of the window's frame tells nothing of a sent corner.
    fn wait_after_report(&mut self, place: FocusedAt, at: f64) {
        let until = at + Self::UNANSWERED_WAIT;
        if place.corner.is_some() {
            self.corners.iter_mut().for_each(|corner| corner.wait_until(until, WaitFrom::Report));
        }
        self.sizes.iter_mut().for_each(|size| size.wait_until(until, WaitFrom::Report));
    }

    fn same_sizes(one: &[Vec2; 2], other: &[Vec2; 2]) -> bool {
        one.iter().zip(other).all(|(one, other)| (*one - *other).abs().max_elem() <= FocusedAt::SAME)
    }

    /// Adds `to`, sent in `sent_in` as the `order`th, at the end of `places` unless it is the last one there, and returns
    /// whether it did.
    fn add_to<T>(places: &mut Vec<Sent<T>>, to: Option<T>, (sent_in, order): (u64, u64), same: impl Fn(&T, &T) -> bool) -> bool {
        let Some(to) = to else { return false };
        if let Some(last) = places.last_mut().filter(|last| same(&last.to, &to)) {
            last.until = None;
            last.sent_in = sent_in;
            return false;
        }
        places.push(Sent { to, until: None, if_refused: false, sent_in, order });
        places.drain(..places.len().saturating_sub(Self::MOST));
        true
    }

    /// Drops the places the window did not come to in time ([`Sent::until`]).
    fn expire(&mut self, now: f64) {
        self.corners.retain(|corner| corner.is_awaited(now));
        self.sizes.retain(|size| size.is_awaited(now));
    }

    /// Drops the sent places after the window stays near the last one for [`SentPlaces::SETTLE_WAIT`].
    /// Returns the remaining wait while it is there.
    fn settle(&mut self, place: Option<FocusedAt>, now: f64) -> Option<f64> {
        if self.corners.is_empty() && self.sizes.is_empty() {
            return None;
        }
        let at_last = place.is_some_and(|place| {
            let at_size = self.sizes.last().is_none_or(|sizes| sizes.to.iter().any(|size| place.has_size(*size, FocusedAt::SLACK)));
            at_size && self.corners.last().is_none_or(|corner| place.lies_at(corner.to, FocusedAt::SLACK))
        });
        if !at_last {
            self.at_last_since = None;
            return None;
        }
        let left = *self.at_last_since.get_or_insert(now) + Self::SETTLE_WAIT - now;
        if left <= 0.0 {
            *self = Self::default();
        }
        (left > 0.0).then_some(left)
    }
}

/// How many times the user moved or resized `viewport`'s window, or it took the focus again ([`Record::user_moves`]).
fn user_moves(ctx: &Context, viewport: ViewportId) -> u64 {
    PerViewport::<Record>::with_existing(ctx, viewport, |record| record.user_moves).unwrap_or(0)
}

/// The window a palette shown again gives the focus back to ([`Record::focus_back`]).
#[derive(Clone, Copy)]
struct FocusBack {
    to: ViewportId,
    /// The pass time until which it may ([`FOCUS_HANDOFF_WAIT`]).
    due: f64,
    /// How many reports of the app's activity ([`Shared::activity_reports`]) had come when the system last told that the app
    /// is active, as the palette was shown or in a root pass since. Only a later report of an inactive app ends the return.
    active_at: Option<u64>,
    /// Whether the palette took the focus already, and the return waits for a minimized window that hides `to` or for a new
    /// report of the app's activity ([`viewport::settle_focus_returns`]). Such a return ends once the palette no longer
    /// has the focus.
    waits: bool,
}

/// One viewport's window record.
#[derive(Default)]
pub(crate) struct Record {
    facts: Option<viewports::Facts>,
    /// The measured traffic-lights inset, kept until the scale changes or full screen ends.
    lights: craft_window::mac::Cache,
    /// What the OS reserves at the window's edges, once measured, in points at interface zoom 1.
    insets: Option<EdgeInsets>,
    kind: Option<WindowKind>,
    /// Whether the window holds an app-modal layer in a mount of its own.
    app_modal: bool,
    /// The builder egui's backend keeps for the window, apart from its visibility and window state: the first builder,
    /// patched with each later one (`builder_recreated`).
    builder: Option<egui::ViewportBuilder>,
    /// The viewport that opened this window.
    owner: Option<ViewportId>,
    /// Whether the builder names the current opener as its owner (`spec::owned_by_opener`). Once true, this stays
    /// true until the viewport closes or becomes a document, even if the current opener is a windowless root. A popup
    /// window is the exception: its host decides it in each pass.
    owned: bool,
    /// Whether the builder names an opener that has an OS window in the current pass.
    has_os_owner: bool,
    /// The window's X11 window and its immediate owner once marked ([`native::own_on_x11`]).
    x11_owned: Option<native::OnX11>,
    x11_owner: Option<native::OnX11>,
    /// The search for the X11 window while it is not marked.
    x11_search: craft_window::native::X11Search,
    /// How many times this viewport's OS window has counted as recreated. The root window's count stays zero.
    recreations: u64,
    /// The frame in which it last did ([`crate::runtime::frame::outermost_frames`]).
    recreated_in: Option<u64>,
    /// The frame whose output finds the window replaced with its owner's, unless the window's own pass in it did first: the
    /// commands of that output reach the window that goes ([`Replaced::WithOwner`]).
    goes_in: Option<u64>,
    /// The owner's recreation count when this viewport last built its window with an owner.
    owner_recreations: Option<u64>,
    /// The next focused pass announces the window's title.
    announce_focus: bool,
    chrome: Option<WindowChrome>,
    /// The caption buttons the app draws in this window.
    captions: Option<Captions>,
    /// The level the window was opened with or last set to; a palette's egui level follows the app's state.
    level: Option<WindowLevel>,
    /// Whether the window is hidden because the app's state hides it (a palette while the main window is minimized or
    /// the root window shows an app-modal layer or a popup over it, or, on Windows, a palette while a window in its
    /// chain of OS owners shows a modal). On Windows this also covers a palette hidden by a minimized OS owner of
    /// the palette or one of its popup openers.
    hidden: bool,
    /// Whether the window stood lowered under an app-modal layer when it was last built.
    lowered: bool,
    /// The level the window was last built at.
    stood_at: Option<egui::WindowLevel>,
    /// The title last given to the window, by its builder or a [`WindowAction`], which winit does not report back on X11. One
    /// the app sends through egui itself does not show here.
    told_title: Option<String>,
    /// The level a command last gave a window no mount opened (the root), unless its builder changed the level since.
    sent_level: Option<egui::WindowLevel>,
    /// The level the window had before [`WindowAction::SetLevel`] put the one in `sent_level` on its way, until
    /// [`note_commands`] sees that command among those of the other windows.
    level_before_set: Option<egui::WindowLevel>,
    /// The visibility and the pointer passthrough a command last gave a window no mount opened, unless its builder
    /// changed them since ([`note_commands`]). With the visibility goes the pass time until which a hidden window can
    /// still report the focus it had.
    sent_visible: Option<(bool, f64)>,
    sent_passthrough: Option<bool>,
    /// Where the app sent the window ([`Record::note_sent_places`]).
    sent_places: SentPlaces,
    /// The limits of the window's inner size, as its builder and the commands last set them, each at the scale it was sent at.
    size_limits: viewports::SizeLimits,
    /// Where the window's own pass last found it.
    own_place: Option<FocusedAt>,
    /// The place from which the next move is measured.
    counted_place: Option<FocusedAt>,
    /// How many of the window's own passes found it moved or resized by the user. A place the app sent it to does not count,
    /// as that leaves the order of the windows as it is. Neither does the root's listing of the window, which can be older
    /// than the window's own pass. A pass that finds the focus back counts too: the window can lose it and take it again,
    /// and come in front with it, before the root's next pass.
    user_moves: u64,
    /// How the app built a window it opened with egui itself, not through a mount, as of the window's last pass.
    built: Option<viewports::Built>,
    /// Whether the window last stood as one of an app without the focus, and the root frame in which that last changed.
    /// A popup window follows a frame after its opener's (`viewport::away_after_opener`).
    stood_away: Option<(bool, Option<u64>)>,
    /// The root frame in which the mounted window last appeared, took its level or was brought forward again.
    /// `None` while the window is hidden.
    in_front_since: Option<u64>,
    /// The dialog appeared under a native dialog or while the app was away, and comes in front of its opener once no native
    /// dialog is open and the app is back, if it still shows.
    pending_appearance_raise: bool,
    /// The root frame in which a press, the focus or the app last brought the window in front of the others at its level
    /// ([`note_came_forward`]).
    came_forward: Option<u64>,
    /// The root frame in which the window last got a pointer press from the window system, including while it had focus,
    /// or opened with the focus. One frame later where the focus put the window in front of another one that came forward
    /// in the same frame (`viewport::raise_covered_popups`).
    pressed_in: Option<u64>,
    /// Whether the window reported the focus in its last pass, and the root's listing of it told no loss since
    /// ([`Record::follow_listing`]).
    focus_in_pass: Option<bool>,
    /// Whether the root's listing of the window has shown the focus that `focus_in_pass` holds. Until then a listing
    /// without the focus can be older than the pass that reported it.
    focus_listed: bool,
    /// Whether the window had the focus as its last pass began ([`WindowHost::focused`]). `facts` can also hold the
    /// root's older listing of the window.
    focused_as_pass_began: bool,
    /// The root frame in which a palette without an opener became shown by the app's state.
    palette_shown_since: Option<u64>,
    /// The root frame since which only a popup of the root window over the window hides it: it shows again once the
    /// popup shows above the palettes ([`lift_layer`]).
    yields_to_popup: Option<u64>,
    /// After the app's state showed the hidden window again: the window that had the OS focus then, which gets the focus
    /// back if the shown window takes it. Showing a window that was open before activates it on Windows and macOS.
    focus_back: Option<FocusBack>,
    /// The root frame in which the window's own pass last read its facts. `None` once [`set_input`] has replaced them with
    /// the root's listing of the window.
    facts_frame: Option<u64>,
    /// The buttons that are down as the viewport's events left the input hook.
    buttons_down: Vec<egui::PointerButton>,
    /// The buttons whose releases the input hook added to the pass's events because the platform sent none.
    synthesized_releases: Vec<egui::PointerButton>,
    /// This pass replayed a synthetic caption cancellation that owns numeric contact cleanup.
    caption_numeric_cleanup: bool,
    /// The held keys the system reported down during their hold, each with the quiet frames in a row since in which it
    /// reported the key up ([`lost_key_releases`]).
    keys_seen_down: Vec<(egui::Key, u8)>,
    /// The frame whose first pass last read the held keys, so a discard pass of the same frame counts no second frame.
    keys_read_frame: Option<u64>,
    /// The touch contact egui turns into the pointer and its primary press, while it is down. The system's mouse
    /// button state does not show that press.
    touch: Option<egui::TouchId>,
    /// The contact before this input's events, when the modal path followed them before the key stage.
    touch_before: Option<Option<egui::TouchId>>,
    /// Whether the user can resize the window; unknown for a window not opened by `show_viewport`.
    resizable: Option<bool>,
    /// Whether the window was opened hidden and its first pass has not run yet.
    awaiting_first_paint: bool,
    passes_pointer: bool,
    #[cfg(feature = "testing")]
    first_route_while_hidden: Option<bool>,
    /// The OS window a test gave this one for the system's window order. It serves for nothing else, unlike `native`.
    #[cfg(feature = "testing")]
    in_order: Option<NativeWindow>,
    /// The root frame in which the dialog started waiting for the palettes to lower.
    awaits_palettes_since: Option<u64>,
    /// The last OS move or resize the window was handed.
    handoff: Option<HandOff>,
    /// The geometry last written to the placement store, so an unchanged window writes nothing.
    placed: Option<Geometry>,
    last_pos: Option<Pos2>,
    last_inner_size: Option<Vec2>,
    /// The window procedure's hit test, once the platform layer installed it.
    sink: Option<HitSink>,
    /// Where on a drag area the window procedure reported a double click for this pass (`hit::band_double_at`).
    band_double: Option<Pos2>,
    /// The title the window was opened with, which finds its OS window.
    title: Option<String>,
    /// The OS window, once found.
    native: Option<NativeWindow>,
    /// The pass of the last failed search for the OS window, so the search repeats only every `SEARCH_EVERY` passes.
    searched: Option<u64>,
    /// The last corner preference accepted by Windows.
    rounded: Option<Corners>,
    /// The opacity the window was last set to; 1 is opaque.
    opacity: Option<f32>,
    /// Windows keeps an existing palette in place with zero opacity while an inline popup covers it.
    opacity_yields_to_popup: bool,
    /// The app runs the window's move from its move band (a dock window's title row, whose move docks the window), so a
    /// press on the band must reach it and the operating system's move loop is not started from the hit test. Set from
    /// the mount's `ViewportOpen::moved_by_app` before each of the window's passes, its first included.
    moved_by_app: bool,
    /// While the app moves the window: the desktop pointer, at the pressed point of the window where the move last put
    /// it. The window's reported place lags the move. While the OS moves it: the system's pointer.
    moved_pointer: Option<host::DesktopPoint>,
    /// Where the pointer let go of a move of the window, in the pass that ends the move ([`note_let_go`]).
    let_go: Option<host::DesktopPoint>,
    /// The `movable` flag last set on the OS window.
    movable_applied: Option<bool>,
    /// The window's normal inner size and corner, from reports and geometry commands. Without an outer rect,
    /// the report's inner origin is a fallback for geometry tracking.
    known: Option<Rect>,
    /// Whether the window's own pass last saw it minimized, maximized or full screen. Its own pass reads the window
    /// before the root's listing may reflect that state.
    known_held: bool,
    /// The latest position and size commands in this root frame. Child reports do not erase them.
    queued_place: (Option<Pos2>, Option<Vec2>),
    /// An explicit outer corner, retained until a later outer report moves it.
    commanded_outer: Option<Pos2>,
    /// The last normal place the window's own pass reported. On Wayland its corner is the origin and its size
    /// comes from the pass's content rect.
    seen: Option<Rect>,
    /// The scale of the window as its own pass last saw it.
    seen_scale: Option<f32>,
    /// The interface zoom the window's reports were last measured at. A change of it moves the window's size in points
    /// with no resize by the user, so the size its caller gave is given anew (`note_seen`).
    seen_zoom: Option<f32>,
    /// The size its caller last gave the window once it opened (`keeps_size`).
    given_size: Option<Vec2>,
    /// The scale at which the window was last seen at `given_size`; `None` until it stands there, so that a size the
    /// OS gives instead, or one from before a restore or a scale change, is not taken for the user's.
    settled: Option<f32>,
    /// The user resized the window, whose caller sized it until then (`keeps_size`).
    user_sized: bool,
    /// Whether that normal report supplied the outer rect.
    seen_outer: bool,
    /// Whether the window's own pass has reported geometry, including when it opened in a held state.
    has_reported_place: bool,
    /// The smallest inner size its caller asks for, as the window's builder carries it.
    min_size: Option<Vec2>,
    /// The largest inner size its caller asks for, as the window's builder carries it.
    max_size: Option<Vec2>,
    /// For a popup window ([`show_popup`]) or a lifted layer's ([`lift_layer`]): the window its layer was opened from,
    /// while the layer shows. For a drop mark's window ([`lift_drop_mark`]): the window the keys belong to.
    opener: Option<ViewportId>,
    /// For the popup window of a layer that leaves the focus on its opener ([`keep_focus_in_opener`]): the opener's window
    /// had the focus in its last pass.
    opener_had_focus: bool,
    /// The popup window of such a layer had the focus in its opener's last pass.
    popup_had_focus: bool,
    /// What such a popup window needed the keys for in its opener's last pass.
    key_need: crate::runtime::focus::KeyNeed,
    /// Such a popup window's layer took the need for the keys, and its window waits for the opener's to have the focus to
    /// take it from there.
    wants_focus: bool,
    /// Such a popup window got the focus, or a press while it has the focus, and has not given the focus back or found
    /// that its layer needs the keys: the pass time from which it gives the focus back.
    owes_focus: Option<f64>,
    /// The opener has a modal layer above the layer this window shows or an app-reported modal that opened after it.
    under_modal: bool,
    /// The window shows a layer of its opener ([`lift_layer`]) or a drop mark ([`lift_drop_mark`]) above the palettes.
    lifted: bool,
    /// A lifted layer's window had the focus in the last frame, and its opener was asked to take it back. A window that
    /// got the focus while a native dialog is open or the system reports the app inactive does not count until its
    /// opener is asked.
    lift_focused: bool,
    /// The window shows only the drop mark of a target in another window ([`lift_drop_mark`]).
    marks: Option<lift::MarkOf>,
    /// The lifted window was covered while a native dialog was open or the system reported the app inactive, and still needs to come in front again.
    lift_restack_owed: bool,
    /// The window an Escape nothing in this one takes goes to: the one it was opened from, where its spec says so
    /// (`WindowSpec::hands_on_cancel`).
    cancel_to: Option<ViewportId>,
}

impl Record {
    /// Whether the window system keeps the window above its owner's.
    fn kept_above_owner(&self, os: Os) -> bool {
        self.has_os_owner && (os == Os::Windows || self.x11_owned.is_some())
    }

    /// X11 palettes and their owned popovers stay above other documents while the app has focus.
    fn stands_at_owner_level(&self, os: Os, away: bool) -> bool {
        let active_x11_tool = !away && self.x11_owned.is_some() && self.kind == Some(WindowKind::Tool) && !self.lifted;
        self.kept_above_owner(os) && !active_x11_tool
    }
}

/// The raise of the window holding an app-modal layer above the palettes the modal lowered. The raise goes out in the
/// frame after a palette was built lowered: a raise in the same frame may reach the OS before the palette's new level
/// does, and the palette, made an ordinary window after it, would stand in front again.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Raise {
    /// No palette has stood lowered under the open modal yet, or no modal is open.
    #[default]
    Waiting,
    /// A palette stood lowered in this root frame. The modal can raise in a later root frame.
    Due(u64),
    /// The modal's window was raised. It is raised again for a palette that comes to stand lowered after.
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

/// When the app sends a window something.
#[derive(Clone, Copy)]
struct Sending {
    /// The interface zoom.
    zoom: f32,
    /// The pass time in seconds.
    time: f64,
    /// The frame whose output sends it ([`crate::runtime::frame::outermost_frames`]).
    frame: u64,
}

impl Sending {
    fn now(ctx: &Context) -> Self {
        Self { zoom: ctx.zoom_factor(), time: pass::now(ctx), frame: crate::runtime::frame::outermost_frames(ctx) }
    }
}

/// How the backend replaces a window.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Replaced {
    /// For its own builder. The commands sent with that builder wait for the new window.
    Itself,
    /// On Windows, because its owner was replaced: the commands sent in that frame reach the window that goes, except the
    /// visibility, which the backend keeps.
    WithOwner,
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

impl Record {
    /// The known geometry with the latest commands queued in this root frame.
    fn queued_geometry(&self) -> Option<Rect> {
        let (pos, size) = self.queued_place;
        self.known.map(|known| Rect::from_min_size(pos.unwrap_or(known.min), size.unwrap_or(known.size())))
    }

    /// A window that shows no pixels is out of desktop hit testing and the tool-window keyboard cycle.
    fn is_hidden(&self) -> bool {
        self.hidden || self.opacity_yields_to_popup
    }

    /// Takes over what `builder` says of a window no mount opened. What a command gave the window before holds until its
    /// builder changes that value or the backend replaces the window. On Windows it also replaces one whose owner's window
    /// it replaced: `owner_recreations` counts those of the window's owner. `sending` is the output with the builder. Returns
    /// how the window was replaced, if it was.
    fn follow_builder(&mut self, builder: &egui::ViewportBuilder, os: Os, owner_recreations: Option<u64>, sending: Sending) -> Option<Replaced> {
        let before = self.built;
        let built = before.unwrap_or_default().patched(viewports::Built::of(builder));
        let owner_before = std::mem::replace(&mut self.owner_recreations, owner_recreations);
        let owner_recreated = os == Os::Windows && owner_before.zip(owner_recreations).is_some_and(|(before, now)| before != now);
        // A window the backend replaces opens as its builder says, though as visible as the one before it.
        let replaced = self.patch_builder(builder, os, owner_recreated, sending);
        let recreated = replaced.is_some();
        if recreated || before.is_some_and(|before| before.level != built.level) {
            // The builder's level reaches the window before that of a command still on its way.
            (self.level, self.sent_level, self.level_before_set) = (None, None, None);
        }
        if recreated || before.is_some_and(|before| before.passes_pointer != built.passes_pointer) {
            self.sent_passthrough = None;
        }
        if before.is_some_and(|before| before.visible != built.visible) {
            self.sent_visible = None;
        }
        self.built = Some(built);
        replaced
    }

    /// Patches the kept builder with `builder` and returns how the backend replaces the window, if it does: for it, or
    /// because it replaced the window's owner (`owner_recreated`). The backend sends a changed place or size to the window
    /// as a command ([`Record::note_sent_places`]) in `sending`.
    fn patch_builder(&mut self, builder: &egui::ViewportBuilder, os: Os, owner_recreated: bool, sending: Sending) -> Option<Replaced> {
        let placed = |builder: &Option<egui::ViewportBuilder>| {
            let builder = builder.as_ref()?;
            Some((builder.position, [builder.inner_size, builder.min_inner_size, builder.max_inner_size]))
        };
        let placed_before = placed(&self.builder);
        let itself = viewport::builder_recreated(&mut self.builder, builder, os).then_some(Replaced::Itself);
        let replaced = itself.or(owner_recreated.then_some(Replaced::WithOwner));
        // A window that opens has the limits its builder names, not those a command gave the one before it, also for the size
        // sent to it here.
        if replaced.is_some() || placed_before.is_none() {
            self.size_limits = self.builder.as_ref().map(viewports::SizeLimits::of).unwrap_or_default();
        }
        if let Some(((corner_before, sizes_before), (corner, sizes))) = placed_before.zip(placed(&self.builder)) {
            let as_sent = [viewports::SentSize::Exact, viewports::SentSize::AtLeast, viewports::SentSize::AtMost];
            let changed = sizes.into_iter().zip(sizes_before).zip(as_sent).filter(|((size, before), _)| size != before);
            let corner = corner.filter(|_| corner != corner_before);
            let sizes: Vec<viewports::SentSize> = changed.filter_map(|((size, _), sent)| size.map(sent)).collect();
            if corner.is_some() || !sizes.is_empty() {
                // The backend sends the changed corner before the changed size.
                self.sent_places.from_builder = self.note_sent_places(corner, sizes, 0, None, sending).map(|added| (added, sending.frame));
            }
        }
        replaced
    }

    /// Takes over whether the root's input lists the window with the focus. A window that runs no pass while it is without
    /// the focus only shows its loss there: a listing that showed the focus its own pass reported and no longer does tells
    /// of one. A listing that never showed that focus can be older than the pass.
    fn follow_listing(&mut self, focused: bool) {
        if self.focus_in_pass != Some(true) {
            return;
        }
        if !focused && self.focus_listed {
            self.focus_in_pass = Some(false);
        }
        self.focus_listed = focused;
    }

    /// Records whether the window's own pass reports the focus, and returns whether it had it before. `lost` tells that the
    /// pass's input has a loss of the focus, after which the window can have taken it again.
    fn follow_focus(&mut self, focused: bool, lost: bool) -> Option<bool> {
        let before = self.focus_in_pass.replace(focused).map(|before| before && !lost);
        self.focus_listed &= focused && before == Some(true);
        before
    }

    /// Records the window's latest place and counts user moves and resizes from the last measured place.
    /// Returns the remaining wait for a sent place to settle.
    fn follow_place(&mut self, now: Option<FocusedAt>, at: f64) -> Option<f64> {
        self.sent_places.expire(at);
        let last = std::mem::replace(&mut self.own_place, now);
        if let Some(place) = now {
            self.size_limits.note_scale(place.scale);
            self.sent_places.wait_after_limit(last, place, at);
        }
        if let Some((before, current)) = self.counted_place.zip(now) {
            if current.moved(before) {
                self.counted_place = now;
                self.sent_places.at_last_since = None;
                if !current.follows(before, &mut self.sent_places, at) {
                    self.user_moves += 1;
                }
            } else if (current.scale - before.scale).abs() > f32::EPSILON || (current.zoom - before.zoom).abs() > f32::EPSILON {
                self.counted_place = now;
            } else {
                let before = last.map_or(before, |last| before.after_small_step(last, current, &self.sent_places));
                // Across a change of the scale only the frame's corner tells a move, so it counts from when it is known.
                self.counted_place = Some(FocusedAt { corner: before.corner.or(current.corner), ..before });
            }
        } else {
            self.counted_place = now;
        }
        if let Some(place) = now {
            self.sent_places.wait_after_report(place, at);
        }
        self.sent_places.settle(now, at)
    }

    /// [`Record::note_sent_places`] for the commands of an output, after what the window's builder of the same output sent.
    fn note_commanded_places(
        &mut self,
        corners: impl IntoIterator<Item = Pos2>,
        sizes: impl IntoIterator<Item = viewports::SentSize>,
        sized_first: usize,
        sending: Sending,
    ) {
        let from_builder = self.sent_places.from_builder.take().filter(|(_, frame)| *frame == sending.frame);
        self.note_sent_places(corners, sizes, sized_first, from_builder.map(|(added, _)| added), sending);
    }

    /// Ends the output that the window's builder and commands so far belong to: what the app sends now comes after it.
    fn end_output(&mut self) {
        self.sent_places.from_builder = None;
        self.goes_in = None;
    }

    /// Keeps where the app sends the window in `sending`, in the window's points at the interface zoom of then: a window
    /// that comes to lie there was not moved by the user. The first `sized_first` of the sizes come before the last corner.
    /// What the window's builder sent with it (`from_builder`) counts as one sending with it. Returns what this added;
    /// `None` when the window has no place yet or is at every sent one.
    fn note_sent_places(
        &mut self,
        corners: impl IntoIterator<Item = Pos2>,
        sizes: impl IntoIterator<Item = viewports::SentSize>,
        sized_first: usize,
        from_builder: Option<Added>,
        Sending { zoom, time, .. }: Sending,
    ) -> Option<Added> {
        self.sent_places.expire(time);
        self.sent_places.sendings += u64::from(from_builder.is_none());
        // The backend turns the points into pixels at the interface zoom of now, also for a window whose own last pass ran
        // at another one.
        let own_place = self.own_place.map(|place| place.at_zoom(zoom));
        // Commands that reach the window together leave it where the last of them puts it.
        let sizes_before = own_place.map(|place| {
            let last = self.sent_places.sizes.last();
            last.map_or([place.inner.size(); 2], |sizes| sizes.to.map(|size| size / place.scale))
        });
        // The window system may have refused the sizes on their way: a limit then resizes the window from the size it has.
        let own_before = own_place.map(|place| [place.inner.size(); 2]);
        let (limits, scale) = (&mut self.size_limits, own_place.map(|place| place.scale));
        let mut exact = false;
        let before = (sizes_before.unwrap_or_default(), own_before.unwrap_or_default());
        // The sizes the window can have when it gets the corner.
        let mut at_corner = before.0;
        let (sizes, own_sizes) = sizes.into_iter().enumerate().fold(before, |(sizes, own_sizes), (nth, sent)| {
            exact |= matches!(sent, viewports::SentSize::Exact(_));
            let sizes = sent.of(sizes, limits, scale);
            if nth < sized_first {
                at_corner = sizes;
            }
            (sizes, sent.of(own_sizes, limits, scale))
        });
        let moved_last = at_corner == sizes;
        // The place of a window that has run no pass is compared with none.
        let place = own_place?;
        if own_sizes != sizes && Some(own_sizes) != own_before {
            self.sent_places.add_if_refused(own_sizes.map(|size| size * place.scale));
        }
        // The last size sent again is on its way again. A limit that allows it does not send it.
        let sent_again = exact && !self.sent_places.sizes.is_empty();
        let sizes = (sent_again || Some(sizes) != sizes_before).then(|| sizes.map(|size| size * place.scale));
        let corner = corners.into_iter().last().map(|corner| corner * place.scale);
        if let Some(added) = from_builder {
            self.sent_places.drop_passed(added, corner, sizes);
        }
        let added = self.sent_places.add(corner, sizes, moved_last);
        // Drop the sent places immediately if the window already lies at all of them within floating-point tolerance.
        let same_corner = self.sent_places.corners.iter().all(|corner| place.lies_at(corner.to, FocusedAt::SAME));
        if same_corner && self.sent_places.sizes.iter().flat_map(|sizes| &sizes.to).all(|size| place.has_size(*size, FocusedAt::SAME)) {
            self.sent_places = SentPlaces::default();
            return None;
        }
        Some(added)
    }

    /// Whether the app keeps a window it opened with egui itself hidden: the last command, else the builder, says so. A
    /// window its builder hides is shown once it reports the focus.
    fn hidden_by_app(&self) -> bool {
        let focused = self.facts.is_some_and(|facts| facts.focus_reported);
        self.sent_visible.map_or_else(|| self.built.is_some_and(|built| built.visible == Some(false)) && !focused, |(on, _)| !on)
    }

    /// Whether the window passes the pointer to the windows behind it.
    fn lets_pointer_through(&self) -> bool {
        self.passes_pointer || self.sent_passthrough.or_else(|| self.built.and_then(|built| built.passes_pointer)) == Some(true)
    }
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

/// The windows put in front on macOS since the last call, in order.
#[cfg(feature = "testing")]
pub(crate) fn take_fronted(ctx: &Context) -> Vec<ViewportId> {
    shared(ctx, |shared| std::mem::take(&mut shared.fronted))
}

/// Gives `viewport`'s window an OS window for the window order, or none.
#[cfg(feature = "testing")]
pub(crate) fn set_native(ctx: &Context, viewport: ViewportId, native: Option<NativeWindow>) {
    PerViewport::<Record>::with(ctx, viewport, |record| record.in_order = native);
}

/// Whether the first hit-test routing attempt preceded the viewport's first reveal.
#[cfg(feature = "testing")]
pub(crate) fn first_route_while_hidden(ctx: &Context, viewport: ViewportId) -> Option<bool> {
    PerViewport::<Record>::with_existing(ctx, viewport, |record| record.first_route_while_hidden).flatten()
}

/// Whether the viewport shows a lifted layer of its opener or a drop mark.
#[cfg(feature = "testing")]
pub(crate) fn is_lifted(ctx: &Context, viewport: ViewportId) -> bool {
    PerViewport::<Record>::with_existing(ctx, viewport, |record| record.lifted).unwrap_or(false)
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

/// Keeps `icon`, the app's icon as the root's theme shows it (`EnvView::app_icon`), as the icon of the app's windows:
/// on a change its window icon is made on the context's jobs, so a large master never decodes in a frame, and once it
/// lands the root window takes it and every child window carries it from its next pass; the windows keep the last
/// icon meanwhile. Called once per root pass; an unchanged icon whose window icon is made costs one pointer compare.
/// macOS keeps the bundle's icon, which the system draws in its own style, and a windowless root has no window of its
/// own.
pub(crate) fn follow_app_icon(ctx: &Context, icon: Option<Arc<AppIconArt>>) {
    let (same, due) = shared(ctx, |shared| {
        let same = match (&shared.app_icon, &icon) {
            (Some(held), Some(given)) => Arc::ptr_eq(held, given),
            (None, None) => true,
            _ => false,
        };
        (same, shared.window_icon_due)
    });
    if same && !due {
        return;
    }
    if !same {
        shared(ctx, |shared| shared.app_icon = icon.clone());
    }
    let shell = shell::base_shell(ctx);
    let shown = shell.runtime == craft_host::target::Runtime::Native && shell.os != Os::Mac;
    let window_icon = match icon.filter(|_| shown) {
        None => None,
        Some(art) => match made_window_icon(ctx, art) {
            Some(made) => made,
            None => {
                shared(ctx, |shared| shared.window_icon_due = true);
                return;
            }
        },
    };
    shared(ctx, |shared| {
        shared.window_icon = window_icon.clone();
        shared.window_icon_due = false;
    });
    if shown && !windowless_root(ctx) {
        ctx.send_viewport_cmd_to(ViewportId::ROOT, egui::ViewportCommand::Icon(window_icon));
    }
}

/// The window icon of `art`, made by a job on the context's queue: `None` while the job runs.
fn made_window_icon(ctx: &Context, art: Arc<AppIconArt>) -> Option<Option<Arc<egui::IconData>>> {
    let base = memory::global("craft-window-icon", ());
    let mut stage = MemoryStage::open(ctx, base);
    let id = memory::sub(base, art.key());
    let made = match pending::poll(&mut stage, id, || Job::new(move |_, _| Ok::<_, Infallible>(art.window_icon()))) {
        Pending::Ready(icon) => Some(icon.clone()),
        Pending::Failed(never) => match *never {},
        Pending::Lost => Some(None),
        Pending::Loading { .. } => None,
    };
    stage.write_back();
    made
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
/// those divided by the interface zoom, the one the coming frame's window facts were measured at.
pub(crate) fn set_input(ctx: &Context) {
    let system = shared(ctx, |shared| shared.system.clone());
    let zoom = ctx.zoom_factor();
    let pointer = system.as_ref().and_then(|system| system.desktop_pointer_sample());
    let buttons = system.as_ref().and_then(|system| system.buttons_held());
    let command = system.as_ref().and_then(|system| system.command_held());
    let active = system.as_ref().and_then(|system| system.app_active());
    let mut discard = false;
    for (viewport, facts) in viewports::reported(ctx) {
        refresh(ctx, viewport, facts);
        // A window whose passes run outside the root's can have run one since the last root pass, in what is already the
        // coming root frame. The facts stored here are older than that pass, and do not count as its own.
        PerViewport::<Record>::with(ctx, viewport, |record| {
            record.facts_frame = None;
            record.follow_listing(facts.focus_reported);
        });
        discard |= ime::take_discard(ctx, viewport);
    }
    shared(ctx, |shared| {
        shared.system_pointer = pointer.and_then(|sample| sample.points.map(|points| Pos2::from(points) / zoom));
        shared.system_pointer_pixels = pointer.and_then(|sample| sample.pixels.map(Pos2::from));
        shared.system_buttons = buttons;
        shared.system_command = command;
        shared.system_active = active;
        shared.activity_reports += 1;
        shared.input_zoom = Some(zoom);
    });
    stacking::read_system(ctx);
    if discard && let Some(system) = &system {
        system.discard_marked_text();
    }
}

/// Whether the system reports `button` up in `viewport` while egui may still hold it, so H4 adds its release: the
/// system reports the buttons it holds, a test or script does not hold the button, and the button is not the primary
/// press of a touch contact (`touching`), which the system does not report.
fn let_go_by_system(ctx: &Context, viewport: ViewportId, held: Option<HeldButtons>, button: egui::PointerButton, touching: bool) -> bool {
    held.is_some_and(|held| !held.contains(held_of(lift::native_held_button(ctx, viewport, button))))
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

/// The quiet frames in a row in which the system must report a held key up before [`lost_key_releases`] lets it go. The
/// second gives a release that is on its way time to arrive.
const KEY_UP_FRAMES: u8 = 2;

/// The wait in seconds before the next pass of a window that holds a key, so the key is read while the window is idle.
const KEY_POLL_SECONDS: f64 = 0.1;

/// H3a: the releases, for the next frame, of the keys `viewport` holds that the system reports up. The window does not
/// always receive a key's release (on macOS an input method can take it), and a held Space would keep a temporary Hand
/// tool. A key is let go after the system reported it down during its hold and then up in [`KEY_UP_FRAMES`] frames in a
/// row that were `quiet`: no key event or focus change arrived in them and no event waits. Any other frame starts the
/// count over, and so does one whose window input is dropped. Its release takes the path of a real one; a real one that
/// still arrives after it finds no held key. Nothing is let go where the system does not tell or while injected input
/// holds the key. Runs after the key stage and reads the keys it holds, once a frame: a discard pass of the same frame
/// reads nothing.
pub(crate) fn lost_key_releases(ctx: &Context, viewport: ViewportId, quiet: bool) -> Vec<raw_input::Arrived> {
    let frame = pass::frame_nr(ctx, viewport);
    if PerViewport::<Record>::with(ctx, viewport, |record| record.keys_read_frame.replace(frame) == Some(frame)) {
        return Vec::new();
    }
    let before = PerViewport::<Record>::with(ctx, viewport, |record| std::mem::take(&mut record.keys_seen_down));
    let Some(system) = shared(ctx, |shared| shared.system.clone()) else { return Vec::new() };
    let quiet = quiet && crate::runtime::frame::window_input(ctx) == crate::runtime::frame::WindowInput::Live;
    let mut seen_down = Vec::new();
    let mut lost = Vec::new();
    for (held, typed) in crate::runtime::keys::pressed_in(ctx, viewport) {
        let (key, typed) = (held.to_egui(), typed.map(craft_keymap::Key::to_egui));
        if injected::held_key(ctx, viewport, typed.unwrap_or(key)) {
            continue;
        }
        let Some(down) = system.key_held(key.name()) else { continue };
        let up_frames = match before.iter().find(|(seen, _)| *seen == key) {
            _ if down => 0,
            Some((_, up_frames)) if quiet => up_frames + 1,
            Some(_) => 0,
            // The system may report every key up when it does not let the app read them.
            None => continue,
        };
        if up_frames < KEY_UP_FRAMES {
            seen_down.push((key, up_frames));
        } else {
            lost.push(raw_input::key_release(ctx, viewport, key, typed));
        }
    }
    PerViewport::<Record>::with(ctx, viewport, |record| record.keys_seen_down = seen_down);
    lost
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
/// pointer, button and modifier state, the injected holds and the viewport's record. `physical_press` tells whether the
/// window system delivered a pointer press, including one that only closed a menu. `absorbed` tells whether a menu of the
/// window took a primary press out of `input`: it counts as a press in the window for the menus of the app's other
/// windows. Returns whether it added an event and whether a native caption event positioned the pointer or sent a button
/// event.
pub(crate) fn input_hook(ctx: &Context, input: &mut RawInput, physical_press: bool, absorbed: bool) -> (bool, bool) {
    let viewport = input.viewport_id;
    let caption = replay_caption_events(ctx, viewport, input);
    // Overwrite on every input pass, including an empty replay, and only for its viewport.
    PerViewport::<Record>::with(ctx, viewport, |record| record.caption_numeric_cleanup = caption.numeric_cleanup);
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
        let modifiers = craft_keymap::Mods { cmd: command, ..craft_keymap::Mods::NONE }.to_egui(base.os);
        input.events.push(egui::Event::ModifiersChanged(modifiers));
    }
    // Under a modal in another viewport the contact was followed before the key stage, on every event of the input.
    let modal_elsewhere = overlay::modal_elsewhere(ctx, viewport);
    let touching = PerViewport::<Record>::with(ctx, viewport, |record| {
        if modal_elsewhere { record.touch.is_some() } else { follow_touch(&input.events, &mut record.touch) }
    });
    let cancelled = lift::take_cancelled_buttons(ctx, viewport);
    let mut lost = Vec::new();
    if !cancelled.is_empty() || (buttons.is_some() && no_button_event) {
        let down = PerViewport::<Record>::with(ctx, viewport, |record| record.buttons_down.clone());
        lost.extend(down.into_iter().filter(|button| {
            if cancelled.contains(button) {
                return !input.events.iter().any(|event| matches!(event, egui::Event::PointerButton { button: reported, .. } if reported == button));
            }
            no_button_event && let_go_by_system(ctx, viewport, buttons, *button, touching)
        }));
    }
    let cancel_press = lost.iter().any(|button| cancelled.contains(button));
    let disarm_click = if cancel_press {
        crate::runtime::pointer::cancel_press_in(ctx, viewport, craft_behavior::PressCancel::Host);
        raw_input::cancelled_click_position(ctx, viewport)
    } else {
        None
    };
    let (released_primary, handed_off) = PerViewport::<Record>::with(ctx, viewport, |record| {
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
        let original_events = input.events.len();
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
            // egui recognizes an ordinary release at a held position as a click. End the held press without a click,
            // then leave the pointer at its last real position when the cancellation is delivered.
            if let Some(disarm) = disarm_click {
                input.events.push(egui::Event::PointerMoved(disarm));
            }
            for button in &lost {
                raw_input::push_release(input, *button, at);
                record.synthesized_releases.push(*button);
            }
        }
        if release {
            raw_input::push_release(input, primary, record.last_pos.unwrap_or(Pos2::ZERO));
            record.synthesized_releases.push(primary);
        }
        if cancel_press
            && let Some(last_pointer) = input.events[..original_events]
                .iter()
                .rposition(|event| matches!(event, egui::Event::PointerMoved(_) | egui::Event::PointerButton { .. } | egui::Event::PointerGone))
            && matches!(input.events[last_pointer], egui::Event::PointerGone)
        {
            // End the press before the pointer leaves. A release after a leave puts egui's pointer back in the owner.
            let synthetic_events = input.events.len() - original_events;
            input.events[last_pointer..].rotate_right(synthetic_events);
        }
        raw_input::follow_buttons(&input.events, &mut record.buttons_down, &mut record.last_pos);
        // The pointer contact holds only a primary press that reached the window: a release of the press ends the
        // contact where its end did not arrive, and a contact whose press a menu or a modal took is not followed.
        if !record.buttons_down.contains(&primary) {
            record.touch = None;
        }
        (release, handed_off)
    });
    if released_primary {
        lost.push(egui::PointerButton::Primary);
    }
    let released = !lost.is_empty();
    if released {
        lift::owner_released_buttons(ctx, viewport, &lost);
    }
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
        .chain(absorbed.then_some(egui::PointerButton::Primary))
        .collect();
    if !buttons.is_empty() {
        note_presses(ctx, viewport, &buttons, |shared| &mut shared.presses);
        if viewport != ViewportId::ROOT {
            crate::runtime::inputs::bump_in(ctx, ViewportId::ROOT, crate::runtime::inputs::Input::Press);
            repaint::request_of(ctx, ViewportId::ROOT);
        }
    }
    if physical_press || caption.pressed {
        let frame = pass::root_frame_nr(ctx);
        PerViewport::<Record>::with(ctx, viewport, |record| record.pressed_in = Some(frame));
        if viewport != ViewportId::ROOT {
            repaint::request_of(ctx, ViewportId::ROOT);
        }
    }
    (released || located, caption.pointed)
}

/// Adds presses of `buttons` in `viewport` to `list`, which keeps the ones of this root frame and the last.
fn note_presses(ctx: &Context, viewport: ViewportId, buttons: &[egui::PointerButton], list: impl FnOnce(&mut Shared) -> &mut Vec<Press>) {
    let at = (pass::root_frame_nr(ctx), pass::pass_nr(ctx, ViewportId::ROOT));
    shared(ctx, |shared| {
        let presses = list(shared);
        presses.retain(|(_, _, (frame, _))| frame + 1 >= at.0);
        presses.extend(buttons.iter().map(|button| (viewport, *button, at)));
    });
}

/// Records the presses of `buttons` that the input hook dropped in `viewport`, for the menus inside the modal of another
/// window that blocks it. A native dialog that blocks every window closes no menu this way.
pub(crate) fn note_blocked_presses(ctx: &Context, viewport: ViewportId, buttons: &[egui::PointerButton]) {
    if buttons.is_empty() || crate::runtime::frame::external_modal_open(ctx) {
        return;
    }
    let Some(modal) = overlay::modal_viewport(ctx, viewport) else { return };
    note_presses(ctx, viewport, buttons, |shared| &mut shared.blocked_presses);
    crate::runtime::inputs::bump_in(ctx, modal, crate::runtime::inputs::Input::Press);
    repaint::request_of(ctx, modal);
}

/// The buttons whose releases the input hook added to the running viewport's events in this pass.
pub(crate) fn synthesized_releases(ctx: &Context) -> Vec<egui::PointerButton> {
    PerViewport::<Record>::with(ctx, pass::current_viewport(ctx), |record| record.synthesized_releases.clone())
}

/// Whether this pass's caption replay owns synthetic numeric contact cleanup.
pub(crate) fn caption_numeric_cleanup(ctx: &Context) -> bool {
    PerViewport::<Record>::with(ctx, pass::current_viewport(ctx), |record| record.caption_numeric_cleanup)
}

/// #1518: after the user switches back to a window, the platform sends no pointer move until the mouse moves, so a
/// wheel turn finds no pointer and scrolls nothing. When `input` turns the wheel before any pointer move or leave of its
/// own, and egui knows no pointer in the viewport, a move to the system pointer (read in [`set_input`]) goes before
/// the wheel, where that pointer lies inside the window. A pinch and a rotation count as a turn: a touchpad's Ctrl+wheel
/// is a pinch by now. It acts on this input's own wheel event only: a rerun pass of the frame has no events, and the next
/// pass knows the pointer, so the move is added once. Returns whether it added it.
fn locate_wheel(ctx: &Context, input: &mut RawInput) -> bool {
    let Some(at) = pointer_of_turn(ctx, input, input.events.iter()) else { return false };
    input.events.insert(0, egui::Event::PointerMoved(at));
    true
}

/// Where the move that [`locate_wheel`] adds before the turn in `events`, the events of `input`, puts the pointer. A turn
/// that comes after a pointer move or leave in `events` has its place from that. The modal filter asks this too: it drops
/// a turn beside the canvas a modal keeps open before that move is added.
pub(crate) fn pointer_of_turn<'a>(ctx: &Context, input: &RawInput, events: impl Iterator<Item = &'a egui::Event>) -> Option<Pos2> {
    let unplaced = |event: &&egui::Event| !matches!(event, egui::Event::PointerMoved(_) | egui::Event::PointerGone);
    if !events.take_while(unplaced).any(raw_input::turns_wheel) {
        return None;
    }
    let viewport = input.viewport_id;
    // egui pushes the viewport after this hook, so its pointer is read by id.
    if ctx.input_for(viewport, |state| state.pointer.latest_pos()).is_some() {
        return None;
    }
    let inner = input.viewports.get(&viewport)?.inner_rect?;
    let at = Pos2::ZERO + (shared(ctx, |shared| shared.system_pointer)? - inner.min);
    Rect::from_min_size(Pos2::ZERO, inner.size()).contains(at).then_some(at)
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
/// when this viewport gains focus or drops a press while a modal in another viewport blocks it. A dropped press
/// also restores the modal window's minimized Windows owners.
pub(crate) fn begin(ctx: &Context) {
    let viewport = pass::current_viewport(ctx);
    let frame = pass::root_frame_nr(ctx);
    // Every pass shares the root frame's output. Carry the last queued size into the next frame.
    // Explicit moves already update the known corner, where a subsequent outer report can supersede them.
    if viewport == ViewportId::ROOT && PerViewport::<Record>::with(ctx, viewport, |record| record.facts_frame != Some(frame)) {
        PerViewport::<Record>::each(ctx, |record| {
            if let (Some(known), Some(size)) = (record.known, record.queued_place.1) {
                record.known = Some(Rect::from_min_size(known.min, size));
            }
            record.queued_place = (None, None);
        });
        shared(ctx, |shared| {
            shared.raised.iter_mut().for_each(|raised| raised.at.fresh = false);
            shared.sunk.iter_mut().for_each(|(_, at)| at.fresh = false);
        });
    }
    root::flush(ctx);
    // A viewport's first pass has no previous facts and is not a focus gain.
    let had_focus_before = PerViewport::<Record>::with(ctx, viewport, |record| record.facts.map(|facts| facts.focused));
    let mut facts = viewports::current(ctx);
    if viewport == ViewportId::ROOT {
        facts.zoom = shared(ctx, |shared| shared.input_zoom);
    }
    refresh(ctx, viewport, facts);
    let (builder, os, now) = (viewports::builder_of_running(ctx), os_of(ctx), pass::now(ctx));
    let focused = facts.focused && (facts.focus_reported || viewports::input_focused(ctx, viewport));
    let own_place = FocusedAt::of(ctx, viewport);
    let opened_with_egui = PerViewport::<Record>::with(ctx, viewport, |record| {
        record.facts_frame = Some(frame);
        record.focused_as_pass_began = focused;
        if record.kind.is_some() {
            record.built = None;
        }
        record.kind.is_none()
    });
    // The backend can have sent the window where its new builder puts it before this pass.
    if opened_with_egui {
        follow_builder(ctx, viewport, &builder, os);
        // The backend replaced it before this pass, so the commands from now on reach the new window.
        PerViewport::<Record>::with(ctx, viewport, |record| record.goes_in = None);
    }
    // The focus as the window's own passes report it: the root's listing of it, which also goes into its facts, can be a
    // frame old.
    let focus = facts.focus_reported;
    let lost_focus = viewports::lost_focus_in_input(ctx);
    let (settles_in, had_focus) = PerViewport::<Record>::with(ctx, viewport, |record| {
        let settles_in = record.follow_place(own_place, now);
        let before = record.follow_focus(focus, lost_focus);
        record.user_moves += u64::from(before == Some(false) && focus);
        if before.is_none() && focus {
            record.pressed_in = Some(frame);
        }
        (settles_in, before)
    });
    if let Some(seconds) = settles_in {
        repaint::request_after(ctx, viewport, seconds);
    }
    PerViewport::<Record>::with(ctx, viewport, |record| {
        if !opened_with_egui {
            return;
        }
        // A hidden window has no focus: the app showed this one by a command no pass put out (eframe runs only the app's
        // logic while its main window is hidden).
        record.sent_visible = record.sent_visible.map(|(on, due)| match facts.focus_reported {
            true => (on || now >= due, due),
            false => (on, now),
        });
    });
    if viewport == ViewportId::ROOT {
        shared(ctx, |shared| shared.immediate.clear());
    } else if !viewports::runs_deferred(ctx) {
        let opener = viewports::parent(ctx);
        shared(ctx, |shared| {
            let immediate = &mut shared.immediate;
            match immediate.iter_mut().find(|(id, _)| *id == viewport) {
                Some(shown) => shown.1 = opener,
                None => immediate.push((viewport, opener)),
            }
            let mut again = vec![viewport];
            while let Some(opener) = again.pop() {
                again.extend(immediate.extract_if(.., |(_, by)| *by == opener).map(|(id, _)| id));
            }
        });
    }
    if facts.focused {
        end_raises_under(ctx, viewport);
    }
    viewport::take_pending_focus_return(ctx, viewport, &facts);
    let title = PerViewport::<Record>::with(ctx, viewport, |record| {
        (facts.focus_reported && std::mem::take(&mut record.announce_focus)).then(|| record.title.clone()).flatten()
    });
    if let Some(title) = title {
        crate::runtime::access::announce(ctx, title, crate::runtime::access::Politeness::Polite);
    }
    reshow_cursor(ctx, viewport);
    if PerViewport::<Record>::with(ctx, viewport, |record| !record.keys_seen_down.is_empty()) {
        repaint::request_after(ctx, viewport, KEY_POLL_SECONDS);
    }
    let (dropped_press, refused_press) = overlay::take_dropped_press(ctx, viewport);
    // A listing that stays behind the window's own passes would show a new gain in each of them. One that is as old as the
    // window's last pass shows no loss that the window took back since: the events of this pass do.
    let listed_gain = had_focus_before == Some(false) && had_focus != Some(true);
    let gained_focus = facts.focused && (listed_gain || (lost_focus && focus && had_focus == Some(false)));
    // A second press can come before the focus that the first one took is seen to go back.
    if dropped_press || (focus && had_focus == Some(false)) {
        note_came_forward(ctx, viewport);
    }
    if (dropped_press || gained_focus)
        && let Some(modal) = blocking_modal(ctx)
    {
        // The window system brought the window forward with the focus: a modal shown above it comes in front again.
        if gained_focus {
            PerViewport::<Record>::with(ctx, viewport, |record| record.in_front_since = record.in_front_since.map(|_| frame));
        }
        if dropped_press {
            restore_modal_owners(ctx, modal);
        }
        // A press the modal refuses does nothing but sound the alert, as an OS modal does (#6023).
        if refused_press {
            craft_window::mac::beep();
        }
        focus_blocking_modal(ctx, modal);
    }
}

/// Records that a press, the focus or the app brought `viewport`'s window in front of the others at its level in this
/// root frame.
fn note_came_forward(ctx: &Context, viewport: ViewportId) {
    let frame = pass::root_frame_nr(ctx);
    PerViewport::<Record>::with(ctx, viewport, |record| record.came_forward = Some(frame));
}

/// Records that `viewport`'s window was raised at `level` without the focus: it comes to the front of the stacking order
/// ([`Shared::stacking`]), over the window that has the focus, until a window takes the focus, the focused one is
/// pressed, moved or resized, or its level changes. Except on macOS, a window raised at the bottom level goes behind the
/// others there instead.
fn note_raised(ctx: &Context, viewport: ViewportId, level: egui::WindowLevel) {
    if level == egui::WindowLevel::AlwaysOnBottom && os_of(ctx) != Os::Mac {
        return note_sunk(ctx, viewport);
    }
    stack_in_front(ctx, &[viewport]);
    let raised = Raised { window: viewport, level, at: SentAt::now(ctx) };
    shared(ctx, |shared| {
        shared.raised.retain(|raised| raised.window != viewport);
        shared.raised.push(raised);
    });
}

/// Records that `viewport`'s window went behind the others at its level, also while it has the focus, until it takes the
/// focus, is raised, or the user presses, moves or resizes it while it has the focus.
fn note_sunk(ctx: &Context, viewport: ViewportId) {
    // A window the window system keeps above its owner stays over it.
    let owned = !viewport::owners_below(ctx, viewport).is_empty();
    let at = SentAt::now(ctx);
    shared(ctx, |shared| {
        shared.stacking.retain(|window| *window != viewport);
        shared.raised.retain(|raised| raised.window != viewport);
        shared.sunk.retain(|(window, _)| *window != viewport);
        if !owned {
            shared.sunk.push((viewport, at));
        }
    });
}

/// Records where `viewport`'s window comes to stand among the others as it takes `levels` in turn from the level
/// `before`. On Windows it comes in front of the ordinary windows as it leaves the topmost level, and stays behind them
/// as it leaves the bottom one. On macOS it comes in front at each level it takes. Elsewhere the window system tells no
/// order, and only a window that leaves its level and comes back over the topmost one counts as raised.
fn note_levels(ctx: &Context, viewport: ViewportId, before: egui::WindowLevel, levels: &[egui::WindowLevel]) {
    use egui::WindowLevel::{AlwaysOnBottom, AlwaysOnTop};
    let Some(&last) = levels.last() else { return };
    if PerViewport::<Record>::with_existing(ctx, viewport, |record| record.lifted) == Some(true) {
        return;
    }
    let steps = || std::iter::once(&before).chain(levels).zip(levels).filter(|(from, to)| from != to);
    let in_front = match os_of(ctx) {
        Os::Mac => steps().next().map(|_| true),
        Os::Windows => steps()
            .filter_map(|step| match step {
                (_, AlwaysOnBottom) => Some(false),
                (AlwaysOnTop, _) | (_, AlwaysOnTop) => Some(true),
                _ => None,
            })
            .last(),
        _ => {
            let through_top = before == AlwaysOnTop || levels.contains(&AlwaysOnTop);
            (last == before && through_top && steps().next().is_some()).then_some(true)
        }
    };
    match in_front {
        Some(true) => note_raised(ctx, viewport, last),
        Some(false) => note_sunk(ctx, viewport),
        None => {}
    }
}

/// [`Record::follow_builder`] for `viewport`, whose window no mount opened, with the place a level its builder changed
/// gives it.
fn follow_builder(ctx: &Context, viewport: ViewportId, builder: &egui::ViewportBuilder, os: Os) {
    let applied = viewport::applied_level(ctx, viewport);
    let (opened, owner, before_set) = PerViewport::<Record>::with(ctx, viewport, |record| {
        (record.built.is_some(), record.built.and_then(|built| built.owner), record.level_before_set)
    });
    let of_owner = |record: &mut Record| (record.recreations, record.recreated_in);
    let owner = builder.owner.or(owner).map(|owner| PerViewport::<Record>::with_existing(ctx, owner, of_owner).unwrap_or_default());
    let sending = Sending::now(ctx);
    let frame = Some(sending.frame);
    let (replaced, level_changed) = PerViewport::<Record>::with(ctx, viewport, |record| {
        let replaced = record.follow_builder(builder, os, owner.map(|(recreations, _)| recreations), sending);
        // The windows this one owns are replaced with it. The root's count stays zero.
        if replaced.is_some() && viewport != ViewportId::ROOT {
            record.recreations += 1;
            record.recreated_in = frame;
        }
        // An owner replaced in an earlier frame took the window with it then.
        if replaced == Some(Replaced::WithOwner) && owner.is_some_and(|(_, recreated_in)| recreated_in == frame) {
            record.goes_in = frame;
        }
        (replaced, before_set.is_some() && record.level_before_set.is_none())
    });
    if replaced.is_some() {
        // The new window does not stand where the one before it was sent.
        shared(ctx, |shared| shared.sunk.retain(|(window, _)| *window != viewport));
    } else if opened {
        // The builder's level reaches the window before one that is on its way, so it changes the level from before that.
        let before = before_set.filter(|_| level_changed).unwrap_or(applied);
        note_levels(ctx, viewport, before, &[viewport::applied_level(ctx, viewport)]);
    }
}

/// Brings `fronts` to the front of the stacking order ([`Shared::stacking`]), the last one in front.
fn stack_in_front(ctx: &Context, fronts: &[ViewportId]) {
    let mut windows = shared(ctx, |shared| shared.stacking.clone());
    let open = viewports::reported(ctx).into_iter().map(|(window, _)| window);
    for window in open.chain(fronts.iter().copied()) {
        if !windows.contains(&window) {
            windows.push(window);
        }
    }
    let stacking = restacked(ctx, &windows, fronts, fronts);
    shared(ctx, |shared| shared.set_stacking(stacking));
}

/// Puts the running `viewport`, which has the focus, back in front of the windows raised over it, or that it was sent
/// behind, when its input presses, moves or resizes it, so its own pass already reads that order; [`follow_activity`]
/// decides the same for every window at the end of the root pass. A window raised or sent back in this root frame stays
/// there: its command runs after the input, unless the window's own pass, or its pass nested in a later frame of a
/// deferred window, reports a move since. A window that took the focus outside the root's pass comes in front in the same
/// way: what its pass sends then comes after the focus. One that took it in the root's pass is left to
/// [`WindowHost::viewports_at`].
fn end_raises_under(ctx: &Context, viewport: ViewportId) {
    let (frame, moves) = (pass::root_frame_nr(ctx), user_moves(ctx, viewport));
    // A lifted layer's window is none of the app's windows, and its focus goes back to its owner.
    let own_focus = |record: &mut Record| record.focus_in_pass == Some(true) && !record.lifted;
    let takes = crate::runtime::frame::runs_outside_root(ctx) && PerViewport::<Record>::with_existing(ctx, viewport, own_focus) == Some(true);
    // One move or gain of the focus counts once: another window can be raised before the root's next pass.
    let (took, before) = shared(ctx, |shared| {
        let held = shared.had_focus.iter().position(|(held, _)| *held == viewport);
        let before = held.map(|at| std::mem::replace(&mut shared.had_focus[at].1, moves));
        let took = before.is_none() && takes;
        if took {
            shared.had_focus.push((viewport, moves));
        }
        // The window that took the focus last stands last, also one that had it before: [`follow_activity`] tells by the
        // order whether another window has taken it since.
        if let Some(at) = held.filter(|_| takes && before != Some(moves)) {
            shared.had_focus[at..].rotate_left(1);
        }
        (took, before)
    });
    if before.is_none() && !took {
        return;
    }
    let moved = before != Some(moves);
    // A move that a pass of the window's own reports came after the commands of the passes before it. One that a pass
    // nested in a deferred window's reports came after the commands of the frames before that window's.
    let last = moved && crate::runtime::frame::in_outermost_pass(ctx);
    let running = crate::runtime::frame::outermost_frames(ctx);
    let stays = |at: SentAt| at.fresh && !last && !(moved && at.frame < running);
    let still_raised = shared(ctx, |shared| {
        let pressed = shared.presses.iter().any(|(window, _, (pressed_in, _))| *window == viewport && *pressed_in == frame);
        let sunk = shared.sunk.iter().find(|(window, _)| *window == viewport).map(|(_, at)| stays(*at));
        let behind = took || sunk == Some(false) || shared.raised.iter().any(|raised| !stays(raised.at));
        if !(pressed || moved) || !behind || sunk == Some(true) {
            return None;
        }
        shared.raised.retain(|raised| stays(raised.at));
        Some(shared.raised.iter().map(|raised| raised.window).collect::<Vec<_>>())
    });
    if let Some(still_raised) = still_raised {
        let fronts: Vec<ViewportId> = std::iter::once(viewport).chain(still_raised).collect();
        stack_in_front(ctx, &fronts);
    }
}

/// The output hook, and [`logic`] for the commands no output carries: records the level, the visibility and the pointer
/// passthrough that a pass's commands give the windows no mount opened, the app's own egui commands included, and where
/// they send every window. egui does not carry a command into the window's builder.
pub(crate) fn note_commands<'a>(ctx: &Context, commanded: impl Iterator<Item = viewports::Commanded<'a>>) {
    for commanded in commanded {
        let nothing = commanded.is_empty();
        let viewports::Commanded { viewport, builder, levels, passes_pointer, visible, corners, sizes, sized_first } = commanded;
        let (mounted, os, now) = (mounted(ctx, viewport), os_of(ctx), pass::now(ctx));
        let due = now + HIDDEN_FOCUS_WAIT;
        // A window no command reaches is followed from its first pass on.
        let followed = PerViewport::<Record>::with_existing(ctx, viewport, |record| record.built.is_some()) == Some(true);
        if !mounted && (!nothing || followed) {
            // The builder reaches the window before the commands do. A window that opens in this frame may not have run a
            // pass yet, nor may a deferred one whose builder changed in it.
            follow_builder(ctx, viewport, builder, os);
        }
        if nothing {
            continue;
        }
        let sending = Sending::now(ctx);
        let goes = PerViewport::<Record>::with(ctx, viewport, |record| {
            record.note_commanded_places(corners, sizes, sized_first, sending);
            record.goes_in == Some(sending.frame)
        });
        // The window that takes the place of one that goes opens as its builder says.
        let (levels, passes_pointer) = if goes { (Vec::new(), None) } else { (levels, passes_pointer) };
        let before_set = PerViewport::<Record>::with(ctx, viewport, |record| record.level_before_set.take_if(|_| !levels.is_empty()));
        let before = before_set.unwrap_or_else(|| viewport::applied_level(ctx, viewport));
        if !mounted {
            PerViewport::<Record>::with(ctx, viewport, |record| {
                record.sent_visible = visible.map(|on| (on, due)).or(record.sent_visible);
                record.sent_passthrough = passes_pointer.or(record.sent_passthrough);
                record.sent_level = levels.last().copied().or(record.sent_level);
            });
        }
        // The backend runs the commands of the windows in the order the output lists them, so of several windows raised in
        // one frame the last one here stands in front.
        note_levels(ctx, viewport, before, &levels);
    }
}

/// The window whose app-modal layer blocks the running viewport ([`overlay::modal_viewport`]).
/// A blocked window drops presses and keys (H5), shows the blocked cursor and refuses to close.
pub(crate) fn blocking_modal(ctx: &Context) -> Option<ViewportId> {
    overlay::modal_viewport(ctx, pass::current_viewport(ctx))
}

/// A preferred window could not be attached. Run the next pass on its layer, including measurement.
/// A windowless root has no visible layer to offer.
pub(crate) fn fall_back_to_layer(ctx: &Context, id: Id) -> bool {
    if pass::current_viewport(ctx) == ViewportId::ROOT && windowless_root(ctx) {
        return false;
    }
    let frame = pass::root_frame_nr(ctx);
    let owner = overlay::running_dialog(ctx).map(|dialog| (pass::current_viewport(ctx), dialog));
    shared(ctx, |shared| shared.failed_windows.push(FailedWindow { id, owner, shown: frame }));
    crate::runtime::egui::sizing::request_discard(ctx, crate::runtime::egui::sizing::Rerun::Layout);
    ctx.request_repaint();
    true
}

/// Keep a refused dialog on its layer for this opening only.
pub(crate) fn keep_fallback(ctx: &Context, id: Id) {
    let frame = pass::root_frame_nr(ctx);
    shared(ctx, |shared| {
        if let Some(window) = shared.failed_windows.iter_mut().find(|window| window.id == id) {
            window.shown = frame;
        }
    });
}

/// A new dialog may reuse the same id before the next frame can retire the closed one's fallback.
pub(crate) fn clear_fallback(ctx: &Context, id: Id) {
    shared(ctx, |shared| shared.failed_windows.retain(|window| window.id != id));
}

/// A host can cancel a dialog on the last pass of a frame, before any layer has registered its id.
pub(crate) fn clear_dialog_fallbacks(ctx: &Context, viewport: ViewportId, dialog: Id) {
    shared(ctx, |shared| shared.failed_windows.retain(|window| window.owner != Some((viewport, dialog))));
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
    if spec.is_none() && shared(ctx, |shared| shared.failed_windows.iter().any(|window| window.id == id)) {
        return false;
    }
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

/// What Ctrl+F6 (`forward`) or Ctrl+Shift+F6 does from `current`: the next or previous of its owner's open tool
/// windows, or the owner after the last; with no tool window open, the next or previous pane of `current`, as F6 does.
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
        PerViewport::<Record>::with(ctx, tool, |record| record.is_hidden()) || overlay::modal_viewport(ctx, tool).is_some()
    });
    if tools.is_empty() {
        // No tool window is open: the key moves to the next window or pane, as `window.nextPane` (F6) does, and also to
        // each window a pane holds behind its shown one (`focus::pane_windows`), which it brings to the front: it cycles
        // every panel of a window whose panels are all docked, a covered one included.
        crate::runtime::keys::queue_window_cycle(ctx, current, forward);
        return;
    }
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
    /// Whether the palette window has an OS owner itself, so on Windows it stands as an ordinary window in every state.
    pub owned: bool,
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
    let (facts, owned) = PerViewport::<Record>::with_existing(ctx, viewport, |record| {
        record.facts.filter(|_| record.level == Some(WindowLevel::Palette)).map(|facts| (facts, record.has_os_owner))
    })??;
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
    Some(PopupRoom { origin, room, owned })
}

/// Whether a primary press landed, in this root frame (or in the last one, unless the popup window `appeared` in
/// this one), in a window of the app other than the running viewport (the popup's opener, whose own presses its layer
/// stack judges), the windows in `family` (the popup window and the windows of the layers in its family) and the popup
/// windows opened from any of them. With `blocked`, a press that a modal blocked in such a window counts too.
pub(crate) fn pressed_elsewhere(ctx: &Context, family: &[ViewportId], appeared: bool, blocked: bool) -> bool {
    let opener = pass::current_viewport(ctx);
    let frame = pass::root_frame_nr(ctx);
    let (presses, dropped) = shared(ctx, |shared| (shared.presses.clone(), shared.blocked_presses.clone()));
    let dropped = dropped.into_iter().filter(|_| blocked);
    presses
        .into_iter()
        .chain(dropped)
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
    pressed_outside(ctx, id, (window, any_button), |shared| &shared.presses)
}

/// [`pressed_outside_window`] for the presses that a modal blocked ([`note_blocked_presses`]).
pub(crate) fn blocked_press_outside_window(ctx: &Context, id: Id, window: ViewportId, any_button: bool) -> bool {
    pressed_outside(ctx, id, (window, any_button), |shared| &shared.blocked_presses)
}

fn pressed_outside(ctx: &Context, id: Id, (window, any_button): (ViewportId, bool), list: impl FnOnce(&Shared) -> &Vec<Press>) -> bool {
    crate::runtime::replay::note_input(ctx, crate::runtime::inputs::Input::Press);
    let Some(opened) = overlay::appeared_at(ctx, id) else { return false };
    let frame = pass::root_frame_nr(ctx);
    let presses = shared(ctx, |shared| list(shared).clone());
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

/// The windows whose modals `viewport` counts as its own, starting with itself and following popup openers up to
/// the first popup beneath a modal.
pub(crate) fn modal_family(ctx: &Context, viewport: ViewportId) -> Vec<ViewportId> {
    let mut family = Vec::new();
    let mut at = Some(viewport);
    while let Some(window) = at.filter(|window| !family.contains(window)) {
        family.push(window);
        at = PerViewport::<Record>::with_existing(ctx, window, |record| record.opener.filter(|_| !record.under_modal)).flatten();
    }
    family
}

/// Whether [`show_viewport`] opened `viewport`'s window: not the root's or one the app opens itself.
fn mounted(ctx: &Context, viewport: ViewportId) -> bool {
    PerViewport::<Record>::with_existing(ctx, viewport, |record| record.kind.is_some()).unwrap_or(false)
}

/// Whether `viewport` is a mounted app-modal window of its own, rather than a child dialog. These windows keep their
/// standing level; a dialog opened from another mounted window keeps the one-off appearance raise.
fn own_modal_window(ctx: &Context, viewport: ViewportId) -> bool {
    if viewport == ViewportId::ROOT {
        return false;
    }
    let owner = PerViewport::<Record>::with_existing(ctx, viewport, |record| record.owner).flatten();
    if owner.is_some_and(|owner| owner != ViewportId::ROOT && mounted(ctx, owner)) {
        return false;
    }
    PerViewport::<Record>::with_existing(ctx, viewport, |record| record.kind.is_some() && record.app_modal).unwrap_or(false)
}

/// Whether an own modal window has been reported by the root state or has already stood on top. The first report changes
/// its level once; the latched level then stays while child modals come and go.
fn own_modal_standing(ctx: &Context, viewport: ViewportId) -> bool {
    if !own_modal_window(ctx, viewport) {
        return false;
    }
    let modal = shared(ctx, |shared| shared.app.modal);
    PerViewport::<Record>::with_existing(ctx, viewport, |record| modal == Some(viewport) || record.stood_at == Some(egui::WindowLevel::AlwaysOnTop))
        .unwrap_or(false)
}

/// Whether no window of the app has focus, as the last root frame's windows reported ([`follow_activity`]): the deferred
/// viewports the app shows with egui itself do not count.
pub(crate) fn app_away(ctx: &Context) -> bool {
    shared(ctx, |shared| shared.app.away)
}

/// Whether a dialog's raise as it appears, or a modal's restore, waits because another app may be in front: the system
/// reports this one inactive, or each of its windows, those it opened with egui itself included, now reports that it has
/// no focus. An unknown focus counts as focused, as it does for [`AppState::away`]: a platform that never reports the
/// focus would hold them forever.
/// `open`: the app's open windows.
fn app_elsewhere(ctx: &Context, open: &[ViewportId]) -> bool {
    shared(ctx, |shared| shared.system_active == Some(false)) || !latest_facts(ctx, open).into_iter().any(|facts| facts.focused)
}

/// The facts of each window of `open`, those the app opened with egui itself included. A window whose pass ran in this
/// frame may know more than the root's input, so its own report counts there. The root's input does not list a window
/// that opened in this frame: one that has not said it is focused may still wait for the focus and counts as unfocused.
/// It still lists one that closed in this frame, which does not count. Neither does a windowless root.
fn latest_facts(ctx: &Context, open: &[ViewportId]) -> Vec<viewports::Facts> {
    let windowless = root::windowless(ctx);
    let frame = pass::root_frame_nr(ctx);
    let listed = viewports::reported(ctx);
    let mut latest: Vec<(ViewportId, viewports::Facts)> = Vec::new();
    PerViewport::<Record>::each_viewport(ctx, |viewport, record| {
        // A mount's window that ran in an earlier pass of this frame may have closed since. `open` lists no window that
        // shows a lifted layer, and none the app opened with egui itself in this frame.
        let closed = record.kind.is_some() && !record.lifted && !open.contains(&viewport);
        let Some(mut facts) = record.facts.filter(|_| record.facts_frame == Some(frame) && !closed) else { return };
        facts.focused &= facts.focus_reported || listed.iter().any(|(window, _)| *window == viewport);
        latest.push((viewport, facts));
    });
    let unrecorded = listed.into_iter().filter(|(window, _)| open.contains(window) && !latest.iter().any(|(recorded, _)| recorded == window));
    let mut facts: Vec<_> = unrecorded.collect();
    facts.extend(&latest);
    facts.into_iter().filter(|(window, _)| !windowless || *window != ViewportId::ROOT).map(|(_, facts)| facts).collect()
}

/// The facts of `viewport`'s window: those of its own pass if it ran in this frame, else those `listed`, the root's input,
/// gives. The list can be frames behind a window's own pass, and until that pass runs in this frame the window's record can
/// still hold the previous root input. `None` for a window that neither tells of.
fn newest_facts(ctx: &Context, viewport: ViewportId, listed: &[(ViewportId, viewports::Facts)]) -> Option<viewports::Facts> {
    let frame = pass::root_frame_nr(ctx);
    let (ran, recorded) =
        PerViewport::<Record>::with_existing(ctx, viewport, |record| (record.facts_frame == Some(frame), record.facts)).unwrap_or_default();
    let listing = || listed.iter().find(|(window, _)| *window == viewport).map(|(_, facts)| *facts);
    if ran { recorded } else { listing().or(recorded) }
}

/// Whether the focus of a modal's window, or a restore that can bring it, has to wait: a native dialog holds the input
/// (`FrameInput::external_modal`) or the system reports the app inactive.
fn modal_focus_blocked(ctx: &Context) -> bool {
    crate::runtime::frame::external_modal_open(ctx) || shared(ctx, |shared| shared.system_active == Some(false))
}

/// Sends restore commands to the modal window's minimized Windows owners, outermost first. The backend processes
/// commands per window in its own order.
/// When a restored owner takes focus, the modal blocks it and the owner's pass in [`begin`] sends `Focus` to the modal's
/// window again. The handoff works in either order of the backend's restore and first `Focus`.
/// A restored window can take the focus, so the restore waits as that focus does ([`modal_focus_blocked`]).
fn restore_modal_owners(ctx: &Context, modal: ViewportId) {
    if os_of(ctx) != Os::Windows {
        return;
    }
    if modal_focus_blocked(ctx) {
        let frame = pass::root_frame_nr(ctx);
        shared(ctx, |shared| shared.modal_restore = Some((modal, frame)));
        return;
    }
    let listed = viewports::reported(ctx);
    for owner in viewport::os_owners(ctx, modal).into_iter().rev() {
        if newest_facts(ctx, owner, &listed).is_some_and(|facts| facts.minimized) {
            viewports::command(ctx, owner, egui::ViewportCommand::Minimized(false));
        }
    }
}

/// Gives the window of `modal`, which blocks a window the user turned to, the OS focus. While a native dialog holds the
/// input or the system reports the app inactive, the focus decision waits for [`focus_modal`].
fn focus_blocking_modal(ctx: &Context, modal: ViewportId) {
    if modal_focus_blocked(ctx) {
        let now = pass::now(ctx);
        shared(ctx, |shared| shared.modal_focus = shared.modal_focus.or(Some(now)));
        // A child pass can see an old activity report. The root pass reads it again and `follow_activity` decides.
        ctx.request_repaint_of(ViewportId::ROOT);
    } else {
        act(ctx, modal, WindowAction::Focus);
    }
}

/// Refuses the current window's close request while a modal blocks it. Restores the modal window's minimized
/// Windows owners and focuses the modal's window. Both wait while a native dialog holds the input or the system reports
/// the app inactive. Returns whether it refused the close.
fn refuse_close_under_modal(ctx: &Context) -> bool {
    let Some(modal) = blocking_modal(ctx) else { return false };
    if root::windowless(ctx) && pass::current_viewport(ctx) == ViewportId::ROOT {
        // A close that ends a windowless root for its last document window is asked again once the modal is gone.
        shared(ctx, |shared| shared.end_pending |= !shared.had_documents);
    }
    viewports::cancel_close(ctx);
    restore_modal_owners(ctx, modal);
    focus_blocking_modal(ctx, modal);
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
    let viewport = pass::current_viewport(ctx);
    publish_regions(ctx, viewport);
    sync_movable(ctx);
    if viewport != ViewportId::ROOT {
        if is_document(ctx, viewport) {
            if follow_modal_places(ctx, viewport) {
                ctx.request_repaint_of(ViewportId::ROOT);
            }
            if os_of(ctx) == Os::Windows {
                follow_document_layers(ctx, viewport);
            }
        }
        return;
    }
    let frame = pass::root_frame_nr(ctx);
    shared(ctx, |shared| {
        shared.close_requests.clear();
        shared.failed_windows.retain(|window| window.shown == frame);
    });
    lift::drop_closed_owners(ctx);
    keep_left_out(ctx);
    follow_documents(ctx);
    let app_focused = follow_app(ctx);
    mark_window::settle(ctx);
    follow_overlays(ctx);
    if follow_modal_places(ctx, ViewportId::ROOT) {
        ctx.request_repaint();
    }
    follow_layout(ctx, viewports::current(ctx).focused);
    follow_system_reader(ctx, app_focused);
    // The root window's placement is the app's `main` entry; a windowless root has no window to place, and one that lies
    // over the desktop keeps the placement it had as a window.
    follow_desktop_place(ctx);
    if stands_over_desktop(ctx) {
        placement::left_full_screen_for_desktop(ctx);
    } else if !root::windowless(ctx) {
        placement::observe_root_standard(ctx);
        if shared(ctx, |shared| shared.store.is_some()) {
            record_placement(ctx, ViewportId::ROOT, craft_window::restore::MAIN, &viewports::current(ctx));
        }
    }
    flush_store(ctx);
}

/// Counts the windows that a root pass left out as still open while egui discards that pass: the pass that runs in its
/// place can show them again. A window left out of that one too has closed, and so has the window of a layer that closed
/// ([`viewport::close_popup`]). A window opened in a discarded pass counts at once. Runs at the end of the root pass,
/// before [`follow_activity`] reads the app's state from its windows. A discard can still be asked for after it, so it
/// notes what the windows left out of any other pass take with them ([`take_back_left_out`]).
fn keep_left_out(ctx: &Context) {
    let discarded = ctx.will_discard();
    shared(ctx, |shared| {
        let shown: Vec<ViewportId> = shared.kept.0.iter().copied().filter(|window| !shared.shown.contains(window)).collect();
        let immediate = shared.kept.1.iter().copied().filter(|(window, _)| !shared.immediate.iter().any(|(id, _)| id == window));
        let immediate: Vec<(ViewportId, ViewportId)> = immediate.collect();
        shared.left_out.clear();
        shared.before_end = None;
        if discarded {
            shared.left_out.extend(shown.iter().copied().chain(immediate.iter().map(|(window, _)| *window)));
            shared.shown.extend(shown);
            shared.immediate.extend(immediate);
        } else if !(shown.is_empty() && immediate.is_empty()) {
            shared.before_end = Some(BeforeEnd {
                left_out: (shown, immediate),
                app: shared.app,
                app_focused: shared.app_focused,
                stacking: shared.stacking.clone(),
                raised: shared.raised.clone(),
                sunk: shared.sunk.clone(),
                had_focus: shared.had_focus.clone(),
                focus_opening: shared.focus_opening.clone(),
                popup_stack: shared.popup_stack.clone(),
                raise: shared.raise,
                lowered_anew: shared.lowered_anew,
                modal_focus: shared.modal_focus,
                modal_restore: shared.modal_restore,
                modal_opened: shared.modal_opened,
                blocked_presses: shared.blocked_presses.clone(),
            });
        }
        shared.kept = (shared.shown.clone(), shared.immediate.clone());
    });
}

/// The output hook: counts the windows that the root pass left out as still open when egui discards the pass
/// (`discarded`) and its end hook could not tell, since what asked for the discard ran after it. The end took them for
/// closed, and egui dropped the commands it sent them: their focus, their raise and their place among the windows are
/// as before it, for the pass that runs in its place. What the end sent the windows that did show stays sent.
pub(crate) fn take_back_left_out(ctx: &Context, discarded: bool) {
    shared(ctx, |shared| {
        let Some(before) = shared.before_end.take().filter(|_| discarded) else { return };
        let (shown, immediate) = before.left_out;
        let left_out = |window: ViewportId| shown.contains(&window) || immediate.iter().any(|(id, _)| *id == window);
        if before.app.modal.is_some_and(left_out) {
            shared.raise = before.raise;
            shared.lowered_anew |= before.lowered_anew;
            shared.modal_focus = before.modal_focus;
            shared.modal_restore = before.modal_restore;
            shared.modal_opened = before.modal_opened;
            // The end dropped them with the modal, whose menus they still close.
            shared.blocked_presses = before.blocked_presses;
        }
        shared.app = before.app;
        // A focus the app gained in a window that did show has activated the system reader.
        shared.app_focused |= before.app_focused;
        let raised_since: Vec<Raised> = shared.raised.iter().copied().filter(|raised| !before.raised.contains(raised)).collect();
        shared.raised = before.raised;
        shared.raised.retain(|raised| raised_since.iter().all(|since| since.window != raised.window));
        shared.raised.extend(raised_since);
        shared.stacking = before.stacking;
        shared.sunk = before.sunk;
        shared.had_focus = before.had_focus;
        shared.focus_opening.extend(before.focus_opening.into_iter().filter(|(popup, _, _)| left_out(*popup)));
        // Each popup window left out goes back over the one it stood on.
        let mut place = 0;
        for held in before.popup_stack {
            match shared.popup_stack.iter().position(|(popup, _)| *popup == held.0) {
                Some(at) => place = at + 1,
                None if left_out(held.0) => {
                    shared.popup_stack.insert(place, held);
                    place += 1;
                }
                None => {}
            }
        }
        shared.kept.0.extend(shown);
        shared.kept.1.extend(immediate);
    });
}

/// [`follow_activity`], in which the focus and the raise that the app's modal is due wait for the next pass while a discarded
/// one left windows out: egui drops the commands of such a window, and the focus it last reported may be gone.
fn follow_app(ctx: &Context) -> bool {
    let Some(modal) = shared(ctx, |shared| shared.app.modal.filter(|_| !shared.left_out.is_empty())) else {
        return follow_activity(ctx);
    };
    let frame = pass::root_frame_nr(ctx);
    let (focus, raise, anew) = shared(ctx, |shared| {
        let raise = shared.raise;
        if matches!(raise, Raise::Due(_)) {
            // A raise due in this frame is not sent before the next one.
            shared.raise = Raise::Due(frame);
        }
        (shared.modal_focus.take(), raise, shared.lowered_anew)
    });
    let app_focused = follow_activity(ctx);
    shared(ctx, |shared| {
        if shared.app.modal != Some(modal) {
            return;
        }
        shared.modal_focus = shared.modal_focus.or(focus);
        if matches!((raise, shared.raise), (Raise::Due(_), Raise::Due(_))) {
            shared.raise = raise;
            // A palette lowered in this pass gets its own raise in a later frame.
            shared.lowered_anew |= anew;
        }
    });
    app_focused
}

/// Makes the saved Standard position available to the application's final persistence callback.
pub(crate) fn on_exit(ctx: &Context) {
    shared(ctx, |shared| shared.standard_restart.graceful = true);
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
///
/// The end of the root pass only notes what [`closes_after_last_document`] decides by from the pass's output: a plugin
/// whose end hook runs after the runtime's can still ask egui to discard the pass.
fn follow_documents(ctx: &Context) {
    if !root::windowless(ctx) {
        return;
    }
    let documents = shared(ctx, |shared| shared.shown.clone()).into_iter().any(|viewport| is_document(ctx, viewport));
    let blocked = blocking_modal(ctx).is_some();
    shared(ctx, |shared| shared.ended_pass = Some((documents, blocked)));
}

/// The output hook: whether the output of the root pass in which a windowless root's last document window is gone asks the
/// root to close ([`follow_documents`]). A pass that egui discards (`discarded`) only notes that a document window opened:
/// the pass that runs in its place can show other windows.
pub(crate) fn closes_after_last_document(ctx: &Context, discarded: bool) -> bool {
    let Some((documents, blocked)) = shared(ctx, |shared| shared.ended_pass.take()) else { return false };
    if discarded {
        shared(ctx, |shared| shared.had_documents |= documents);
        return false;
    }
    shared(ctx, |shared| {
        let ended = std::mem::replace(&mut shared.had_documents, documents) && !documents;
        let pending = !documents && (shared.end_pending || ended);
        shared.end_pending = pending && blocked;
        pending && !blocked
    })
}

/// The close path of the root window, for the app's `logic`: a close request goes to the platform quit where the
/// platform has one (the window stays for the quit to close); otherwise egui goes on as it would. Call it last in
/// `logic`, after the app's own close decision, so it sees the decision's `CancelClose`. It belongs in `logic`
/// because eframe runs no UI pass for a minimized or hidden window and closes it itself; on macOS that close is the
/// Touch Bar crash `craft_quit` exists to avoid. `app::run` calls it; apps that call `install` themselves do too.
///
/// It also takes note of the window commands the app sent before it in `logic`, for [`WindowHost::viewports_at`]: while
/// every window is hidden eframe runs `logic` without a pass, and no pass's output carries them.
pub fn logic(ctx: &Context) {
    if root_close_asked(ctx) && !refuse_close_under_modal(ctx) && craft_quit::quit() {
        viewports::cancel_close(ctx);
    }
    if !crate::runtime::frame::in_pass(ctx) {
        PerViewport::<Record>::each(ctx, Record::end_output);
        let queued = viewports::queued(ctx);
        note_commands(ctx, queued.iter().map(|(viewport, builder, commands)| viewports::Commanded::of(*viewport, builder, commands)));
    }
}

/// Whether `viewport` is the root window and lies over the desktop ([`WindowHost::set_root_over_desktop`]).
fn lies_over_desktop(ctx: &Context, viewport: ViewportId) -> bool {
    viewport == ViewportId::ROOT && shared(ctx, |shared| shared.over_desktop)
}

/// Where the OS reports the root window, in desktop points at interface zoom 1, and whether it reports full screen. A
/// minimized window reports no place. Any viewport's pass can ask.
fn root_place(ctx: &Context) -> (Option<Rect>, bool) {
    let Some(facts) = ctx.input(|input| input.raw.viewports.get(&ViewportId::ROOT).map(viewports::facts_of)) else { return (None, false) };
    // The rect was measured at the input's zoom, not at one the frame has set since.
    let zoom = shared(ctx, |shared| shared.input_zoom).unwrap_or_else(|| ctx.zoom_factor());
    (facts.inner.map(|inner| inner * zoom), facts.fullscreen)
}

/// Whether `a` and `b` are one place, up to the rounding of a rect measured at two interface zooms.
fn same_place(a: Rect, b: Rect) -> bool {
    (a.min - b.min).abs().max_elem() < 0.1 && (a.max - b.max).abs().max_elem() < 0.1
}

/// Whether the root window is where it lay over the desktop: while it does, and after it stopped until the OS reports
/// it somewhere else. A window in full screen is not there, also when both cover the whole screen.
fn stands_over_desktop(ctx: &Context) -> bool {
    let (at, fullscreen) = root_place(ctx);
    shared(ctx, |shared| shared.over_desktop || !fullscreen && shared.over_desktop_at.is_some_and(|held| at.is_none_or(|at| same_place(at, held))))
}

/// Keeps where the root window lies over the desktop, and forgets it once the OS reports the window somewhere else.
/// Full screen is not a place of the window: it can return from there to where it lay over the desktop.
fn follow_desktop_place(ctx: &Context) {
    let (Some(at), false) = root_place(ctx) else { return };
    shared(ctx, |shared| {
        if shared.over_desktop {
            shared.over_desktop_at = Some(at);
        } else if shared.over_desktop_at.is_some_and(|held| !same_place(at, held)) {
            shared.over_desktop_at = None;
        }
    });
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
    let viewport = pass::current_viewport(ctx);
    let movable = viewports::movable(ctx) && !lies_over_desktop(ctx, viewport);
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

/// The stacking order ([`Shared::stacking`]) of `windows`, back to front, with `fronts` in front, the last one foremost. A
/// window that comes to the front brings the owners it is kept above ([`viewport::owners_below`]) and every window kept
/// above them with it. Each stays above its owner, also one that got its owner while neither came to the front. `came`
/// are those of the `fronts` that came to the front since the last order. Except on Windows, another one only stays in
/// front: of the windows it would bring, those that stood over the front before it stay with it and the others stay where
/// they are. Marking a window that lies in front as belonging to another on X11 moves neither, and a window that comes to
/// the front does not bring the owner of another one along.
fn restacked(ctx: &Context, windows: &[ViewportId], fronts: &[ViewportId], came: &[ViewportId]) -> Vec<ViewportId> {
    let mut stacking = shared(ctx, |shared| shared.stacking.clone());
    stacking.retain(|viewport| windows.contains(viewport));
    let owners = |viewport: ViewportId| viewport::owners_below(ctx, viewport);
    let before = stacking.clone();
    let stood = |viewport: &ViewportId| before.iter().position(|stacked| stacked == viewport);
    let brings_all = |front: &ViewportId| came.contains(front) || os_of(ctx) == Os::Windows;
    for (at, front) in fronts.iter().enumerate() {
        let under = fronts.iter().take(at).filter(|front| !brings_all(front)).filter_map(stood).max();
        let brings = |viewport: &ViewportId| brings_all(front) || under.is_some_and(|under| stood(viewport) > Some(under));
        let top = owners(*front).last().copied().unwrap_or(*front);
        // The windows that never had the focus stand behind the ones that had it.
        let known = windows.iter().filter(|viewport| !stacking.contains(viewport)).chain(&stacking);
        let mut group: Vec<(usize, ViewportId)> = known
            .filter_map(|viewport| {
                let owners = owners(*viewport);
                let belongs = *viewport == top || owners.contains(&top);
                (*viewport == *front || (belongs && brings(viewport))).then_some((owners.len(), *viewport))
            })
            .collect();
        group.sort_by_key(|(depth, viewport)| (*depth, viewport == front));
        stacking.retain(|viewport| group.iter().all(|(_, raised)| raised != viewport));
        stacking.extend(group.into_iter().map(|(_, viewport)| viewport));
    }
    // Owners go before the windows they own, and of those the front ones first, as each comes right over its owner.
    let mut owned: Vec<(usize, ViewportId, ViewportId)> = windows
        .iter()
        .filter(|viewport| !stacking.contains(viewport))
        .chain(&stacking)
        .rev()
        .filter_map(|viewport| {
            let owners = owners(*viewport);
            Some((owners.len(), *viewport, *owners.first()?))
        })
        .collect();
    owned.sort_by_key(|(depth, ..)| *depth);
    for (_, viewport, owner) in owned {
        let place = |of: ViewportId| stacking.iter().position(|stacked| *stacked == of);
        let (own, Some(under)) = (place(viewport), place(owner)) else { continue };
        if own.is_none_or(|own| own < under) {
            stacking.retain(|stacked| *stacked != viewport);
            let over = stacking.iter().position(|stacked| *stacked == owner).map_or(stacking.len(), |at| at + 1);
            stacking.insert(over, viewport);
        }
    }
    stacking
}

/// Keeps the app's state and the stacking order of its windows current from the windows' facts. A palette's window
/// level and visibility follow the state: the mounts build their viewports with the state of the moment, and a change
/// asks for the next frame. Runs at the end of the root pass, inside which every child window's pass of the frame
/// has run, so each window's focus is the one its own pass reported after its input batch. The app's windows are the
/// root's and those the mounts showed in this frame, a window opened in it included. The app is away when every one
/// of them reports that it has no focus: the batch that took focus from one window gave it to no other. A window
/// with no facts yet is unknown, and the app is not away while one is. Nor is it while an immediate viewport the app
/// showed with egui itself in this frame reports the focus. The app is also away whenever the system reports it inactive
/// ([`WindowSystem::app_active`]), whatever its windows reported.
///
/// Each time a palette comes to stand lowered under an app-modal layer (the modal opens, the palette opens or shows
/// again under it, the app gets the focus back), the modal's window is raised above it.
/// A window that has the keyboard when a modal comes to block it drops the keys the modal needs, so the modal's window
/// takes the keyboard from it ([`focus_modal`]). Returns whether a window of the app has the focus.
fn follow_activity(ctx: &Context) -> bool {
    let shown = shared(ctx, |shared| std::mem::take(&mut shared.shown));
    let tools = tool_windows_in(ctx, &shown);
    shared(ctx, |shared| shared.tool_windows = tools);
    // A windowless root has no window whose focus could be reported: only the shown ones count.
    let windows: Vec<ViewportId> = std::iter::once(ViewportId::ROOT).filter(|_| !root::windowless(ctx)).chain(shown).collect();
    let focus: Vec<Option<bool>> =
        windows.iter().map(|viewport| PerViewport::<Record>::with(ctx, *viewport, |record| record.facts.map(|facts| facts.focused))).collect();
    let focused: Vec<ViewportId> = windows.iter().zip(&focus).filter(|(_, focus)| **focus == Some(true)).map(|(viewport, _)| *viewport).collect();
    // The root's input lists a window that opened in this frame, and leaves out one that closed in it, only from the
    // next frame on. The palettes follow a modal in such a window at once, in the frame the change asks for.
    let live: Vec<ViewportId> = viewports::reported(ctx).into_iter().map(|(viewport, _)| viewport).collect();
    let immediate: Vec<ViewportId> = shared(ctx, |shared| std::mem::take(&mut shared.immediate)).into_iter().map(|(viewport, _)| viewport).collect();
    let followed = windows.iter().copied().chain(immediate.iter().copied().filter(|viewport| !mounted(ctx, *viewport)));
    let opened = windows.iter().copied().filter(|viewport| !live.contains(viewport));
    let open: Vec<ViewportId> =
        live.iter().copied().filter(|viewport| windows.contains(viewport) || !mounted(ctx, *viewport)).chain(opened).collect();
    // A viewport the app shows with egui itself may have opened in this frame too, with a modal in it.
    let open_now: Vec<ViewportId> = open.iter().copied().chain(followed.clone().filter(|viewport| !open.contains(viewport))).collect();
    viewport::settle_owed_focus(ctx, &open_now);
    viewport::settle_focus_returns(ctx, &windows, viewport::Settling { open: &open_now, ran: &immediate });
    let top_modal = overlay::app_modal_with_opened_among(ctx, open.clone());
    let modal = top_modal.map(|(viewport, _)| viewport);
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
    // window takes it. A popup window that reported the focus can lose it again while the windows settle, and each
    // window's focus is read in its own pass, so a frame in which it moves between two of them can show none focused:
    // the wait of an opened popup window runs to its end. The OS can also give the focus of a closed popup window to a
    // third window before the opener gets it, so only the opener's report ends that wait.
    // A window whose platform has not said it is focused (a focus it reports as unknown) is still waiting for it.
    let has_focus = |viewport: &ViewportId| {
        PerViewport::<Record>::with_existing(ctx, *viewport, |record| record.facts.is_some_and(|facts| facts.focus_reported)).unwrap_or(false)
    };
    let reported: Vec<ViewportId> = followed.filter(has_focus).collect();
    let unfocused = reported.is_empty() && focus.iter().all(|focus| *focus == Some(false));
    // A window that shows a layer above the palettes may take the focus as it appears or is pressed, and its owner takes
    // it back: the app is not away meanwhile either.
    let lifting = lift::focus_on_its_way(ctx, now);
    let handoff = shared(ctx, |shared| {
        if shared.tracked_move.is_some_and(|tracked| !windows.contains(&tracked)) {
            shared.tracked_move = None;
        }
        shared.focus_handoff = shared.focus_handoff.filter(|(to, due)| now < *due && !to.is_some_and(|to| reported.contains(&to)));
        shared.focus_opening.retain_mut(|(popup, due, had)| {
            *had |= reported.contains(popup);
            windows.contains(popup) && now < *due
        });
        // A focus return can go to a window the app opens itself, which is not among the shown windows: every window the
        // root's input lists is still open.
        let returns = |(to, from, due): &(ViewportId, ViewportId, f64)| {
            let elsewhere = reported.iter().any(|window| window != to && window != from);
            live.contains(to) && !reported.contains(to) && !elsewhere && now < *due
        };
        shared.focus_returning.retain(&returns);
        shared.focus_return_pending.retain(&returns);
        let opening = shared.focus_opening.iter().map(|(_, due, _)| *due);
        let returning = shared.focus_returning.iter().map(|(_, _, due)| *due);
        shared.focus_handoff.map(|(_, due)| due).into_iter().chain(opening).chain(returning).chain(lifting).filter(|due| now < *due).reduce(f64::max)
    });
    // The system tells whether the app is active where it can: an app it reports inactive is away whatever its windows
    // last reported, so a focus loss the app never received (one dropped while the computer slept) does not keep the
    // palettes above other apps. While a shown palette or lifted layer is topmost, or while the system and the windows
    // disagree on an app with shown palettes, or with a dialog's raise, a modal's restore or focus, or a lifted window's
    // focus that waits for the app to be active, the system is asked again every ACTIVE_POLL_SECONDS, since such a lost
    // change starts no pass of its own.
    let active = shared(ctx, |shared| shared.system_active);
    let waits_for_activation = || {
        let raise = |window: &ViewportId| PerViewport::<Record>::with(ctx, *window, |record| record.pending_appearance_raise);
        shared(ctx, |shared| shared.modal_restore.is_some() || shared.modal_focus.is_some()) || windows.iter().any(raise) || lift::waits(ctx)
    };
    let inactive = active == Some(false);
    if let Some(due) = handoff.filter(|_| unfocused) {
        repaint::request_after(ctx, ViewportId::ROOT, due - now);
    }
    // AppKit can report neither window focused for a pass as the blocked editor takes focus.
    let own_modal = windows.iter().any(|window| own_modal_window(ctx, *window));
    let away = inactive || (unfocused && handoff.is_none() && !(own_modal && active == Some(true)));
    let palettes: Vec<egui::WindowLevel> = windows.iter().filter_map(|viewport| viewport::shown_palette_level(ctx, *viewport)).collect();
    let poll = match active {
        Some(true) => !away && (palettes.contains(&egui::WindowLevel::AlwaysOnTop) || lift::has_topmost_window(ctx)),
        // A window still reports focus while the system reports the app inactive: the focus change that would start the
        // pass after the app is activated again may never arrive either. Nor does it for a window whose focus is unknown.
        // `unfocused` leaves out the windows the app opened with egui itself and the lifted ones.
        Some(false) if unfocused => waits_for_activation() && latest_facts(ctx, &open).iter().any(|facts| facts.focused),
        Some(false) => own_modal || !palettes.is_empty() || waits_for_activation(),
        None => false,
    };
    if poll {
        repaint::request_after(ctx, ViewportId::ROOT, ACTIVE_POLL_SECONDS);
    }
    viewport::raise_appeared(ctx, &windows, &open);
    let frame = pass::root_frame_nr(ctx);
    // The windows the app opened with egui itself stand among the others.
    let own = live.iter().copied().filter(|viewport| *viewport != ViewportId::ROOT && !mounted(ctx, *viewport));
    let stacked: Vec<ViewportId> = windows.iter().copied().chain(own.clone()).collect();
    let in_front: Vec<ViewportId> = focused.iter().copied().chain(own.filter(has_focus)).collect();
    // So does a window that got a press, and then one that opened, was shown again or took its level: over the others, but
    // for the one that has the focus.
    let came_in = |since: fn(&Record) -> Option<u64>| {
        let came = |viewport: &ViewportId| PerViewport::<Record>::with_existing(ctx, *viewport, |record| since(record)).flatten() == Some(frame);
        let order = shared(ctx, |shared| shared.stacking.clone());
        let place = |viewport: &ViewportId| order.iter().position(|stacked| stacked == viewport);
        let mut coming: Vec<ViewportId> = windows.iter().copied().filter(|viewport| came(viewport) && !in_front.contains(viewport)).collect();
        // Those of one frame keep their order: the window system tells nothing of theirs. Of the ones that opened in it the
        // smaller comes in front, as among the windows that never came to the front.
        let host = WindowHost::of(ctx);
        let area = |viewport: &ViewportId| if place(viewport).is_none() { host.area(*viewport).unwrap_or_default() } else { 0.0 };
        coming.sort_by(|a, b| {
            let [a_place, b_place] = [a, b].map(|viewport| place(viewport).unwrap_or(usize::MAX));
            a_place.cmp(&b_place).then_with(|| area(b).total_cmp(&area(a)))
        });
        coming
    };
    let mut coming = came_in(|record| record.pressed_in);
    let appeared = came_in(|record| record.in_front_since);
    coming.retain(|viewport| !appeared.contains(viewport));
    coming.extend(appeared);
    // A window that takes the focus comes in front of the ones raised before it, and so does the focused one when the user
    // presses, moves or resizes it: the app sees no press on a frame the system draws.
    let has_focus: Vec<(ViewportId, u64)> = in_front.iter().map(|viewport| (*viewport, user_moves(ctx, *viewport))).collect();
    // A press counts as it arrives, also one the app holds back for a later frame.
    let has_press = |viewport: &ViewportId| PerViewport::<Record>::with_existing(ctx, *viewport, |record| record.pressed_in).flatten() == Some(frame);
    let arrived: Vec<ViewportId> = in_front.iter().copied().filter(has_press).collect();
    // The root's input can still list a deferred window without the focus that its own pass reported. That focus and its
    // moves have counted, so they do not count again once the listing shows it. A window that has the focus in its own
    // pass of this frame, or by a listing that is newer than that pass, has taken it since: the deferred one's next focus
    // is a new one.
    let reports_focus = |window: ViewportId, in_frame: bool| {
        let reports = |record: &mut Record| record.focus_in_pass == Some(true) && (!in_frame || record.facts_frame == Some(frame));
        PerViewport::<Record>::with_existing(ctx, window, reports) == Some(true)
    };
    let had_focus = shared(ctx, |shared| shared.had_focus.clone());
    let had_before = |window: &ViewportId, at: usize| had_focus[..at].iter().any(|(held, _)| held == window);
    let unlisted = |window: &ViewportId| stacked.contains(window) && !in_front.contains(window) && reports_focus(*window, false);
    let last_unlisted = had_focus.iter().enumerate().rfind(|(_, (window, _))| unlisted(window));
    let counted = last_unlisted
        .filter(|(at, _)| in_front.iter().all(|window| had_before(window, *at) && !reports_focus(*window, true)))
        .map(|(_, counted)| *counted);
    let (raised, sunk, came) = shared(ctx, |shared| {
        let took_or_moved = has_focus.iter().filter(|window| !shared.had_focus.contains(window)).map(|(window, _)| *window);
        let pressed = shared.presses.iter().filter(|(window, _, (at, _))| *at == frame && in_front.contains(window)).map(|(window, ..)| *window);
        let coming: Vec<ViewportId> = took_or_moved.chain(pressed).chain(arrived).collect();
        shared.had_focus = has_focus;
        shared.had_focus.extend(counted);
        shared.raised.retain(|raised| raised.at.fresh || (coming.is_empty() && stacked.contains(&raised.window)));
        // The focus a window kept does not bring it back in front of the ones it was sent behind.
        shared.sunk.retain(|(window, at)| at.fresh || (stacked.contains(window) && !coming.contains(window)));
        (std::mem::take(&mut shared.raised), shared.sunk.clone(), coming)
    });
    let raised: Vec<Raised> =
        raised.into_iter().filter(|raised| raised.at.fresh || viewport::applied_level(ctx, raised.window) == raised.level).collect();
    let in_front = in_front.into_iter().filter(|viewport| sunk.iter().all(|(window, _)| window != viewport));
    let raised_now = raised.iter().filter(|raised| raised.at.fresh).map(|raised| raised.window);
    let came: Vec<ViewportId> = came.into_iter().chain(coming.iter().copied()).chain(raised_now).collect();
    let coming = coming.into_iter().filter(|viewport| sunk.iter().all(|(window, _)| window != viewport));
    let fronts: Vec<ViewportId> = coming.chain(in_front).chain(raised.iter().map(|raised| raised.window)).collect();
    shared(ctx, |shared| shared.raised = raised);
    let stacking = restacked(ctx, &stacked, &fronts, &came);
    let documents_yield = modal.is_some_and(|modal| !lift::lifts_modal_of(ctx, modal));
    let native_dialog = crate::runtime::frame::external_modal_open(ctx);
    let (repaint, raise, native_raise_deferred) = shared(ctx, |shared| {
        shared.set_stacking(stacking);
        let mut app = AppState { away, modal, minimized, documents_yield, native_raise_deferred: shared.app.native_raise_deferred };
        let lowered = std::mem::take(&mut shared.lowered);
        let anew = std::mem::take(&mut shared.lowered_anew) || lowered.iter().any(|viewport| !shared.stood_lowered.contains(viewport));
        let modal_changed = app.modal != shared.app.modal;
        let opened = top_modal.map(|(_, opened)| opened);
        let previous_opened = std::mem::replace(&mut shared.modal_opened, opened);
        if modal_changed || opened > previous_opened {
            shared.modal_focus = app.modal.map(|_| now + MODAL_FOCUS_WAIT);
        }
        // A restore asked for in this frame is for the new modal, not the one that was on top before.
        if modal_changed || opened != previous_opened {
            // A popup that stayed open under the closed modal takes none of the presses it blocked.
            shared.blocked_presses.clear();
            shared.modal_restore = shared.modal_restore.filter(|(owed, asked)| Some(*owed) == app.modal && *asked == frame);
        }
        let (step, raise) = match shared.raise {
            _ if modal_changed || app.away || app.minimized => (Raise::Waiting, None),
            // The raise would also put the modal's window over a native dialog: one that is due, or comes to be, waits
            // until the dialog is closed.
            step if native_dialog => (if step == Raise::Done && !anew { Raise::Done } else { Raise::Waiting }, None),
            Raise::Waiting if !lowered.is_empty() => (Raise::Due(frame), None),
            Raise::Due(since) if since >= frame => (shared.raise, None),
            // A palette lowered in the frame of the raise also gets a raise in a later frame.
            Raise::Due(_) => (if anew { Raise::Due(frame) } else { Raise::Done }, app.modal),
            Raise::Done if anew => (Raise::Due(frame), None),
            step => (step, None),
        };
        if native_dialog && step == Raise::Waiting && app.modal.is_some() {
            app.native_raise_deferred = true;
        } else if app.modal.is_none() || (!native_dialog && (modal_changed || (step == Raise::Done && raise.is_none()))) {
            app.native_raise_deferred = false;
        }
        shared.raise = step;
        shared.stood_lowered = lowered;
        let native_raise_deferred = app.native_raise_deferred;
        let changed = std::mem::replace(&mut shared.app, app) != app;
        (changed || matches!(step, Raise::Due(_)), raise, native_raise_deferred)
    });
    // A mounted window normally gets its standing from the builder; a raise deferred by a native dialog is still sent
    // when it comes due.
    if let Some(modal) = raise.filter(|id| !mounted(ctx, *id) || native_raise_deferred) {
        act(ctx, modal, WindowAction::Raise);
    }
    viewport::stack_popups(ctx, &windows, &stacked);
    if !native_dialog
        && shared(ctx, |shared| shared.modal_restore.is_some() && shared.left_out.is_empty())
        && !app_elsewhere(ctx, &open)
        && let Some((owed, _)) = shared(ctx, |shared| shared.modal_restore.take())
    {
        restore_modal_owners(ctx, owed);
    }
    if let Some(modal) = modal {
        focus_modal(ctx, modal, &stacked);
    }
    if repaint {
        ctx.request_repaint();
    }
    !(focused.is_empty() && reported.is_empty())
}

/// Gives the window of `modal`, the app's top modal, the OS focus when one of `windows` that it blocks still has it
/// [`MODAL_FOCUS_WAIT`] after the modal opened; once per modal. With the focus elsewhere by then (in the modal's own
/// window, in an OS dialog, in another app) nothing is sent. While a native dialog holds the input
/// (`FrameInput::external_modal`), a blocked window can still report a focus it lost to the dialog, and the modal's
/// window would come over the dialog: the decision waits until the dialog is closed. While the system reports the app
/// inactive, the focus is in another app even if a blocked window still reports it, and the decision waits as well. So
/// does the focus a blocked window passes on meanwhile ([`focus_blocking_modal`]).
/// The windows include those the app opened with egui itself.
fn focus_modal(ctx: &Context, modal: ViewportId, windows: &[ViewportId]) {
    let Some(due) = shared(ctx, |shared| shared.modal_focus) else { return };
    let blocked = |viewport: ViewportId| overlay::modal_viewport(ctx, viewport) == Some(modal);
    let wait = due - pass::now(ctx);
    if wait > 0.0 {
        if windows.iter().any(|viewport| blocked(*viewport)) {
            repaint::request_after(ctx, ViewportId::ROOT, wait);
        }
        return;
    }
    if modal_focus_blocked(ctx) {
        return;
    }
    shared(ctx, |shared| shared.modal_focus = None);
    let frame = pass::root_frame_nr(ctx);
    let listed = viewports::reported(ctx);
    let focused = |viewport: ViewportId| newest_facts(ctx, viewport, &listed).is_some_and(|facts| facts.focus_reported);
    // `windows` has none that the app opened with egui itself in this frame: the root's input lists it from the next one on.
    let mut windows = windows.to_vec();
    PerViewport::<Record>::each_viewport(ctx, |viewport, record| {
        if record.kind.is_none() && record.facts_frame == Some(frame) && viewport != ViewportId::ROOT && !windows.contains(&viewport) {
            windows.push(viewport);
        }
    });
    if !focused(modal) && windows.iter().any(|viewport| focused(*viewport) && blocked(*viewport)) {
        act(ctx, modal, WindowAction::Focus);
    }
}

/// The app-modal and popup layers of the root window that palette windows yield to. A palette that stands above the
/// root window's layers ([`viewport::stands_above_layers`]) yields to none of them.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct PalettesYield {
    /// An app-modal layer shows in the root window.
    modal: bool,
    /// The desktop position of at least one inline popup in the root window is unknown.
    unknown_popup: bool,
    /// The desktop rects of the root window's inline popups in the space the app's windows share
    /// ([`host::desktop_scale_of`]).
    popups: Vec<Rect>,
}

impl PalettesYield {
    /// Whether a popup layer covers a palette window at `window` (its outer rect in the same desktop space; `None`
    /// while unknown).
    fn popup_covers(&self, window: Option<Rect>) -> bool {
        self.unknown_popup || (!self.popups.is_empty() && window.is_none_or(|window| self.popups.iter().any(|popup| popup.intersects(window))))
    }
}

/// Records the root window's app-modal and popup layers. While a modal shows, palette-level documents, lifted layer
/// windows, and palettes that stand above the root's layers ([`viewport::stands_above_layers`]) stay shown. So do the
/// palettes the root window owns on Windows, behind the modal ([`follow_inline_modals`]). Other palette windows hide. A
/// popup over a palette's window is shown above it ([`lift_layer`]), and the palette stays.
/// Where the popup could not be lifted, an overlapping palette hides while the popup shows, so a click on the palette
/// cannot bring it over the layer.
/// A palette away from every popup stays shown while the user opens a menu or a flyout. The palettes' mounts hide and
/// show them as they do for the app's state ([`show_viewport`]), asked for by a repaint when it changes. Runs at the end
/// of the root pass, where the layers of the running viewport are the root's. Focus moving between the app's windows
/// does not touch it. A floating layer that takes keys only in its own focus scope (a canvas's task bar) is neither, so
/// the palettes stay.
fn follow_overlays(ctx: &Context) {
    let overlay::ModalsAndPopups { modals, popups } = overlay::modals_and_popups(ctx);
    let modal = !modals.is_empty();
    let modals_changed = follow_inline_modals(ctx, ViewportId::ROOT, modals);
    let popups = inline_layer_rects(ctx, popups);
    let shows = PalettesYield { modal, unknown_popup: popups.is_none(), popups: popups.unwrap_or_default() };
    let documents = shared(ctx, |shared| !shared.document_popups.is_empty() || !shared.inline_modals.is_empty()).then(|| viewports::reported(ctx));
    if shared(ctx, |shared| {
        let before = (shared.document_popups.len(), shared.inline_modals.len());
        if let Some(documents) = documents {
            let open = |owner: ViewportId| documents.iter().any(|(id, facts)| *id == owner && !facts.minimized);
            shared.document_popups.retain(|(owner, _)| open(*owner));
            shared.inline_modals.retain(|(owner, _)| *owner == ViewportId::ROOT || open(*owner));
        }
        let closed = before != (shared.document_popups.len(), shared.inline_modals.len());
        std::mem::replace(&mut shared.palettes_yield, shows.clone()) != shows || closed || modals_changed
    }) {
        ctx.request_repaint();
    }
}

/// Records the app-modal and popup layers of the Windows document window `owner`, at the end of its pass.
fn follow_document_layers(ctx: &Context, owner: ViewportId) {
    let overlay::ModalsAndPopups { modals, popups } = overlay::modals_and_popups(ctx);
    let modals_changed = follow_inline_modals(ctx, owner, modals);
    let places = inline_layer_rects(ctx, popups).unwrap_or_else(|| vec![Rect::EVERYTHING]);
    let places = Some(places).filter(|places| !places.is_empty());
    if shared(ctx, |shared| keep_places(&mut shared.document_popups, owner, places)) || modals_changed {
        ctx.request_repaint_of(ViewportId::ROOT);
    }
}

/// Records where the app-modal layers `modals` of the running window `owner` show inline, at the end of its pass. On
/// Windows a palette `owner` owns stays above it in the window stack, so a modal layer over the palette shows in a
/// window above it ([`lift_layer`]) and the palette stays behind that window. A palette over a modal layer that does not
/// show in such a window yet (it fades in, or the app has no focus) hides until the layer does. So does a palette over
/// the part of a floating layer or toast that reaches past the modal it is over. A window is not recorded,
/// and its palettes hide, while a modal of it can show in no other window (it fills its window or a region of it, or it
/// is the app's own egui modal) or has no known place. Returns whether the record changed.
fn follow_inline_modals(ctx: &Context, owner: ViewportId, modals: Vec<(Id, Option<Rect>)>) -> bool {
    let own_modal = crate::runtime::frame::app_modal(ctx).is_some_and(|(viewport, _)| viewport == owner);
    let recorded = os_of(ctx) == Os::Windows && !modals.is_empty() && !own_modal;
    let modals = modals.into_iter().map(|(id, rect)| Some((id, rect?))).collect::<Option<Vec<_>>>().filter(|_| recorded);
    let places = modals.and_then(|mut layers| {
        layers.extend(overlay::beside_modals(ctx));
        inline_layer_rects(ctx, layers)
    });
    shared(ctx, |shared| keep_places(&mut shared.inline_modals, owner, places))
}

/// Records where the app-modal layers of the running window `owner` show in the window itself, at the end of its pass. A
/// document window over one of them makes way for it ([`viewport::covers_modal_of`]). A modal that fills the window counts
/// as the whole of it, and so does the app's own egui modal, whose rect is unknown. A window whose place is unknown has no entry. Returns whether the record changed.
fn follow_modal_places(ctx: &Context, owner: ViewportId) -> bool {
    let mut modals = overlay::modal_rects(ctx);
    if crate::runtime::frame::app_modal(ctx).is_some_and(|(viewport, _)| viewport == owner) {
        modals.push((Id::NULL, None));
    }
    let window = viewports::current(ctx).inner.map_or(Rect::EVERYTHING, |inner| Rect::from_min_size(Pos2::ZERO, inner.size()));
    let modals: Vec<(Id, Rect)> = modals.into_iter().map(|(id, rect)| (id, rect.unwrap_or(window))).collect();
    let places = Some(modals).filter(|modals| !modals.is_empty()).and_then(|modals| inline_layer_rects(ctx, modals));
    let open: Vec<ViewportId> = viewports::reported(ctx).into_iter().map(|(window, _)| window).collect();
    shared(ctx, |shared| {
        shared.modal_places.retain(|(window, _)| *window == owner || *window == ViewportId::ROOT || open.contains(window));
        keep_places(&mut shared.modal_places, owner, places)
    })
}

/// Keeps `places` as the entry of `owner` in `entries`, or no entry for `None`. Returns whether that changed `entries`.
fn keep_places(entries: &mut Vec<(ViewportId, Vec<Rect>)>, owner: ViewportId, places: Option<Vec<Rect>>) -> bool {
    let at = entries.iter().position(|(id, _)| *id == owner);
    match (at, places) {
        (None, None) => false,
        (Some(at), None) => {
            entries.remove(at);
            true
        }
        (Some(at), Some(places)) => std::mem::replace(&mut entries[at].1, places.clone()) != places,
        (None, Some(places)) => {
            entries.push((owner, places));
            true
        }
    }
}

/// The desktop rects of those of the running window's `layers` that show in no window above the palettes; `None` when
/// the window's place is unknown.
fn inline_layer_rects(ctx: &Context, layers: Vec<(Id, Rect)>) -> Option<Vec<Rect>> {
    let window = viewports::current(ctx);
    let origin = window.inner.map(|inner| inner.min.to_vec2());
    let scale = host::desktop_scale_of(ctx, &window);
    // A layer without a size yet (a submenu in the pass that opens it) covers nothing.
    let covers = |(id, rect): &(Id, Rect)| (rect.is_positive() || !rect.is_finite()) && !lift::is_lifted(ctx, *id);
    layers
        .into_iter()
        .filter(covers)
        .map(|(_, rect)| {
            let desktop = rect.translate(origin.filter(|_| rect.is_finite())?);
            Some(Rect::from_min_max(desktop.min * scale, desktop.max * scale))
        })
        .collect()
}

/// On the root window's focus gain, re-reads the desktop's caption layout and gives the root frame the change.
fn follow_layout(ctx: &Context, focused: bool) {
    shared(ctx, |shared| {
        let was_focused = std::mem::replace(&mut shared.root_focused, focused);
        if focused
            && !was_focused
            && let Some(layouts) = &mut shared.layouts
            && layouts.on_focus()
            && let Some(Frame::Integrated(captions)) = &mut shared.root_frame
        {
            captions.layout = layouts.layout().clone();
        }
    });
}

/// Activates the system reader when a window takes focus after all windows were unfocused.
fn follow_system_reader(ctx: &Context, focused: bool) {
    let was_focused = shared(ctx, |shared| std::mem::replace(&mut shared.app_focused, focused));
    if focused && !was_focused {
        crate::runtime::env::system::set_active(ctx, true);
    }
}
