//! `ToolHost` (8.3): maps a canvas's background press, hover and keys to the calls of a [`CanvasTool`].
//!
//! The host runs in the canvas's body, on the [`ToolPass`] the canvas published there ([`tool_pass`]). Within one pass
//! the order is input, tool, picture: the canvas settles its view and press before its body runs, the body shows its
//! canvas controls, then runs the host, then shows the picture, so the picture shows what this pass's press and moves
//! did without a second pass.
//!
//! 1. `ToolPass::press` is the press the arena's winner left for the background: a press on a canvas control
//!    part never reaches the tool. One pass carries one phase; a click inside one pass reaches the tool as `press` then
//!    `release`, and a press that moved past slop before it came up as `press`, `drag` and `release`: the tool decides
//!    a drag from whether `drag` was called.
//! 2. `takes(button, mods)` decides whether a button starts a gesture. On a canvas with a view a middle-button pan
//!    belongs to the canvas (unless its navigation leaves the middle button to the tool, `MiddlePress::Tool`); on a
//!    canvas without one the middle press is a tool press, and the canvas's wheel share
//!    reaches [`CanvasTool::wheel`] before the pointer events.
//! 3. Escape during a drag arrives as a cancelled press ([`PressCancel`](craft_behavior::PressCancel)) and calls `cancel` once.
//! 4. Keys the canvas holds as intents (arrows, Enter, Escape) go to `key` while the canvas has focus; a text part
//!    inside the canvas takes its own keys before they are routed here. Enter and Escape carry Alt and Shift
//!    (`ToolContext::mods`). While nothing in the window has focus, the arrows, Enter and Escape are offered too, so a
//!    tool holding a gesture or a pending edit commits and cancels before the canvas is clicked; one the tool leaves
//!    goes on to the scopes around it. A focused field or control keeps its own Enter and Escape, and so does a modal
//!    layer open over the canvas, a dialog that keeps the canvas usable included. A session control shown in the canvas
//!    body (a crop frame, a transform box: `KeyUse::session`) takes these keys first.
//! 5. The deletes and the plain keys are the app's unless the tool claims them ([`CanvasTool::claims`]). The host
//!    reads the claims at the end of every pass, after the pointer events and keys, and holds the claimed chords from
//!    the app's shortcuts in the next pass, while the canvas or nothing in the window has focus and no modal layer is
//!    open: a plain Delete with nothing to delete runs the app's Edit > Clear.
//!    A tool that claims the nudges has AccessKit Increment and Decrement on its node, and they reach `key` as the
//!    arrows toward and away from the reading end.
//! 6. The tool paints over the canvas and requests its cursor at tool priority, within the view on the canvas's layer.
//! 7. A drag ([`CanvasTool::autoscrolls`]) or a hover ([`CanvasTool::autoscrolls_on_hover`]) in the band inside the
//!    canvas edge or past it reports [`ToolHostResponse::past_edge`] and the pass's
//!    [`ToolHostResponse::scroll`]; the app moves its view by it with [`Autoscroll::scroll`].
//!
//! The host keeps its state under the canvas's id ([`ToolPass::id`]), so two canvases never share a
//! gesture, and hands the tool the canvas's view from the pass ([`ToolContext::space`]). A tool changes the view
//! with [`ToolContext::set_view`]; the host keeps it inside the document as the canvas does (Overscroll off) and
//! reports the last one in [`ToolHostResponse::view`]. A view set with [`ToolContext::ease_view`] eases in the
//! canvas's one zoom ease, which the canvas shows from its next pass. `run` also paints the tool's readout;
//! [`ToolHostResponse::readout`] repeats it as data.
//!
//! The context carries the pass's env ([`ToolContext::units`], [`ToolContext::words`]), the canvas's snapping
//! ([`Canvas::snap`](super::Canvas::snap), read with [`ToolContext::snap`]) and, in `paint`, the style context ([`ToolContext::style`]). After
//! `paint`, `run` emits what [`CanvasTool::access`] returns as nodes under the canvas's node.
//!
//! Space and the momentary Hand: while a gesture runs the host withholds Space from the shortcuts for the tool, so a
//! Space pressed mid-drag never starts a momentary Hand; the tool reads it with [`ToolContext::held`]. Away from a
//! gesture, Space is the [`MomentaryCommands`](super::MomentaryCommands) Hand, routed to the canvas like the view
//! commands. [`ToolHost::momentary`] takes the app's [`Momentary`] set and `run` feeds it the commands fired for the
//! canvas, so the app plumbs nothing: while a momentary key is held the host runs the set's Hand or Zoom tool in
//! place of the selected tool, and a gesture keeps the tool it began with. An app that switches tools itself from
//! other input asks [`ToolHost::in_gesture`] first and keeps the tool it started the gesture with.
//!
//! Stand-ins: [`ToolHost::stand_in`] gives the tool a press runs while Command or Alt is held and the selected tool
//! does not take the press, or answers it [`ToolAction::Ignored`]. The order is the momentary tool, then the Command
//! stand-in, then the Alt stand-in, then the selected tool, and the gesture keeps the tool it began with. While the key
//! is held and no gesture runs, hover, cursor, paint and keys are the stand-in's, unless the selected tool takes the
//! press; one that takes it only in places lends them elsewhere ([`CanvasTool::lends`]). [`ToolHost::cancel`], on a host built
//! with the same stand-ins and momentary set, ends a gesture with the tool that holds it, so the app never decides
//! which tool that is. A stand-in that takes over ([`CanvasTool::takes_over`]) takes a plain drag of the selected tool
//! when its key goes down mid-drag: the selected tool's gesture ends there as a release does and the stand-in's begins.
//!
//! Automation: [`ToolHost::inject`] hands each input to the window host's injected input of the canvas's viewport,
//! which delivers it one step per pass in the order injected. A press, move or release is the pointer's own event,
//! with the pen's reading, so it reaches the tool through the canvas's press as a hand's does, and the pass pointer
//! and everything that reads it see it. A held key ([`ToolInput::hold`]) is a step with no key event: it is down
//! ([`ToolContext::held`]) from its pass until the pass of its [`ToolInput::let_go`], and a held key the keymap binds
//! to a [`MomentaryCommands`](super::MomentaryCommands) command runs that momentary tool as the real key does. The window
//! host ends such keys where it drops injected input (a withdrawal, a focus loss, a cancel, the end of the session).
//!
//! Readouts: a tool's [`ToolContext::readout`] rows paint only while the root env's `ShowReadouts` holds, at the root
//! env's [`ReadoutCorner`] of the pointer; its [`ToolContext::hud`] rows always paint, beside the pointer or the point
//! given to [`ToolContext::hud_at`]. A tool's [`ToolContext::tip`] from `hover` shows at the pointer through the
//! framework tooltip, with its look and delay, while no gesture runs; the pointer leaving or a press drops it, and
//! [`ToolHostResponse::tip`] repeats it as data. A secondary click the tool did not take is reported in
//! [`ToolHostResponse::context`], and so are a secondary click the tool took to move the view
//! ([`CanvasTool::secondary_navigates`]: the momentary Hand, whose drag pans) and the Menu key.
//!
//! ```no_run
//! # extern crate craft_ui_canvas as craft_ui;
//! use craft_ui::canvas::{Canvas, CanvasTool, Momentary, ToolHost, tool_pass};
//! use craft_ui::contract::ShowContainer as _;
//! # fn demo(ui: &mut egui::Ui, canvas: Canvas, tool: &mut dyn CanvasTool, momentary: &mut Momentary, view: &mut craft_behavior::CanvasView) {
//! let mut reply = None;
//! let _ = canvas.show(ui, |ui, body| {
//!     // The canvas controls first, then the host, then the picture.
//!     if let Some(pass) = tool_pass(&body.env) {
//!         reply = Some(ToolHost::new().momentary(&mut *momentary).run(ui, &pass, &mut *tool));
//!     }
//! });
//! if let Some(next) = reply.and_then(|reply| reply.view) { *view = next; }
//! # }
//! ```

use super::frame_step;
use super::momentary::{HoldPlace, Momentary, MomentaryCommands, MomentaryTool};
use super::navigate::{Autoscroll, NavigationOptions};
use super::readout::{corner as readout_corner, shown as readouts_shown};
use super::tool::{CanvasTool, DragRequest, HudRequest, March, ToolAccess, ToolAction, ToolClaims, ToolContext, ToolKey, ToolPointer, ToolRequests};
use super::zoom_motion::{self, Steer};
use super::{CanvasSpace, Snap, ToolPass, ViewTarget, context_click};
use crate::canvas_controls::{Measure, SmartGuides, SmartLine};
use crate::canvas_controls::{paint_lines, paint_measures};
use crate::contract::ghost::ReadoutCorner;
use crate::contract::{Tooltip, style_of, tooltip};
use crate::primitives::{ContentPainterCx, Draw, DrawEnv, PaintRecord};
use crate::runtime::access::{self, Name, Role, SubDecl, SubNode};
use crate::runtime::commands::{self, CommandSet, FirePhase, FireSource};
use crate::runtime::edit::next_gesture_id;
use crate::runtime::env::{AppValues, Env, EnvValue, EnvView, Label};
use crate::runtime::memory::{global, with_session};
use crate::runtime::overlay::{self, OpenFilter};
use crate::runtime::pointer::{self, PointerFrame};
use crate::runtime::sampler::{self, CanvasGesture};
use crate::runtime::windows::{InjectedPointer, WindowHost};
use crate::runtime::{cursor, drag, frame, keys, lock_keys};
use crate::style::{DataColor, StyleCx};
use craft_behavior::geometry::SnapLine;
use craft_behavior::kurbo;
use craft_behavior::{
    AccessAction, AccessRequest, CancelReason, CanvasView, Cursor, CursorPriority, GestureId, GesturePhase, Intent, PartKey, PartRef, PointerButton,
    PointerEvent, PointerKind, PointerSample, PressPhase, PressStart, PressState,
};
use craft_keymap::{Chord, Key, Mods};
use craft_theme::Variant;
use egui::{Context, Id, Pos2, Rect, Ui, Vec2, ViewportId};
use std::cell::RefCell;
use std::ops::Range;

/// A pointer event or held key from automation, handed to the window host's injected input with
/// [`ToolHost::inject`] and delivered one step per pass in the order injected, as the pointer and the keyboard would
/// deliver it. Positions are screen points.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub enum ToolInput {
    /// A press of `button`, after a move to `pos` when the injected pointer is elsewhere. It reaches the tool as a
    /// hand's press does, through the canvas's press: a press on a canvas control part or off the canvas is not the
    /// tool's, and presses close together in time and place count as a double press.
    #[non_exhaustive]
    Down {
        /// The button.
        button: PointerButton,
        /// The pointer.
        pos: Pos2,
        /// The pen's reading; `None` for a mouse.
        sample: Option<PointerSample>,
        /// The modifiers held.
        mods: Mods,
    },
    /// The pointer moved: a drag while a gesture runs, else a hover.
    #[non_exhaustive]
    Move {
        /// The pointer.
        pos: Pos2,
        /// The pen's reading; `None` for a mouse.
        sample: Option<PointerSample>,
        /// The modifiers held.
        mods: Mods,
        /// Seconds the pointer must rest at `pos` before the step counts as processed; 0 for none.
        rest: f64,
    },
    /// The held button comes up at `pos`, after a move there; the modifiers go with it when no button or key stays
    /// down.
    #[non_exhaustive]
    Up {
        /// The pointer.
        pos: Pos2,
        /// The modifiers held.
        mods: Mods,
    },
    /// `count` presses and releases of `button` at `pos`, one pass each, after a move there: two make a double click,
    /// three a triple click, as the canvas's press counts presses close together in time and place.
    #[non_exhaustive]
    Click {
        /// The button.
        button: PointerButton,
        /// The pointer.
        pos: Pos2,
        /// How many presses.
        count: u32,
        /// The modifiers held.
        mods: Mods,
    },
    /// A key goes down with no key event: the passes from this one on run with the key held
    /// ([`ToolContext::held`]) until its [`ToolInput::LetGo`].
    #[non_exhaustive]
    Hold {
        /// The key.
        key: Key,
    },
    /// A key a [`ToolInput::Hold`] held comes up: the passes after it run without it.
    #[non_exhaustive]
    LetGo {
        /// The key.
        key: Key,
    },
}

impl ToolInput {
    /// A mouse press of `button` at `pos`, with no modifiers.
    pub const fn down(button: PointerButton, pos: Pos2) -> Self {
        ToolInput::Down { button, pos, sample: None, mods: Mods::NONE }
    }

    /// A mouse move to `pos`, with no modifiers.
    pub const fn moved(pos: Pos2) -> Self {
        ToolInput::Move { pos, sample: None, mods: Mods::NONE, rest: 0.0 }
    }

    /// The button coming up at `pos`, with no modifiers.
    pub const fn up(pos: Pos2) -> Self {
        ToolInput::Up { pos, mods: Mods::NONE }
    }

    /// `count` mouse clicks of `button` at `pos` in a row, with no modifiers: 2 is a double click, 3 a triple click.
    pub const fn clicks(button: PointerButton, pos: Pos2, count: u32) -> Self {
        ToolInput::Click { button, pos, count, mods: Mods::NONE }
    }

    /// `key` going down, held until its [`ToolInput::let_go`].
    pub const fn hold(key: Key) -> Self {
        ToolInput::Hold { key }
    }

    /// `key`, held by an earlier [`ToolInput::hold`], coming up.
    pub const fn let_go(key: Key) -> Self {
        ToolInput::LetGo { key }
    }

    /// The input with the modifiers `held`; a held key carries none.
    #[must_use]
    pub fn mods(mut self, held: Mods) -> Self {
        match &mut self {
            ToolInput::Down { mods, .. } | ToolInput::Move { mods, .. } | ToolInput::Up { mods, .. } | ToolInput::Click { mods, .. } => *mods = held,
            ToolInput::Hold { .. } | ToolInput::LetGo { .. } => {}
        }
        self
    }

    /// A move that counts as processed once the pointer has rested `seconds` at its place, as `WindowHost::inject_move`'s
    /// `rest` does: a hover that rests before the reply. The other inputs ignore it.
    #[must_use]
    pub fn rest(mut self, seconds: f64) -> Self {
        if let ToolInput::Move { rest, .. } = &mut self {
            *rest = seconds;
        }
        self
    }

    /// The input as a pen's, with its reading `pen`; a button coming up, clicks and a held key have none.
    #[must_use]
    pub fn sample(mut self, pen: PointerSample) -> Self {
        match &mut self {
            ToolInput::Down { sample, .. } | ToolInput::Move { sample, .. } => *sample = Some(pen),
            ToolInput::Up { .. } | ToolInput::Click { .. } | ToolInput::Hold { .. } | ToolInput::LetGo { .. } => {}
        }
        self
    }
}

/// Labelled values beside the pointer, or beside the point a tool named, as it handed them over with
/// [`ToolContext::readout`], [`ToolContext::hud`] or [`ToolContext::hud_at`].
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct ToolReadout {
    /// The screen point the box sits beside: the pointer, or the point given to [`ToolContext::hud_at`].
    pub at: Pos2,
    /// The rows: a label and its value.
    pub rows: Vec<(Label, String)>,
}

/// What the host did in a pass.
#[derive(Clone, Debug, Default, PartialEq)]
#[must_use = "apply the view and the edge overshoot to the app's view and read the gesture"]
#[non_exhaustive]
pub struct ToolHostResponse {
    /// The gesture's phase, when one began, moved or ended this pass. A pass that began and ended a gesture reports
    /// the end.
    pub gesture: Option<GesturePhase>,
    /// The press the tool answered with [`ToolAction::Ignored`]: the app may use it.
    pub ignored_press: Option<ToolPointer>,
    /// The key the tool took this pass.
    pub took_key: Option<ToolKey>,
    /// How far toward the edge the pointer is, in screen points: into the band inside the view's edge
    /// (`size.hit.edge`) or past it, while a gesture of a tool that autoscrolls runs or a tool that autoscrolls on
    /// hover hovers there.
    pub past_edge: Option<Vec2>,
    /// The autoscroll of this pass, in screen points: the [`Autoscroll`] speed for [`past_edge`](Self::past_edge) over
    /// the pass's step of the runtime's pass clock. The host moves no view: the app moves its own with
    /// `Autoscroll::scroll(&mut view, scroll, size)` and asks for the next pass while it moves.
    pub scroll: Option<Vec2>,
    /// The cursor the tool asked for, after the host requested it.
    pub cursor: Option<Cursor>,
    /// The values the tool wants beside the pointer (or the point it named). The host has painted them already; this is
    /// the data for automation.
    pub readout: Option<ToolReadout>,
    /// The view a tool set with [`ToolContext::set_view`] this pass (the last one, inside the document with Overscroll
    /// off), else the canvas's own ([`ToolPass::view`]): the one view the app copies into its own. A view that
    /// eases is its target; the canvas shows the way there.
    pub view: Option<CanvasView>,
    /// The snap lines of this pass from `snap_rect` and `add_snapped`.
    pub snapped: Vec<SnapLine>,
    /// The distances of this pass from `add_measures`, painted with the snapped lines.
    pub measures: Vec<Measure>,
    /// Where the app opens its canvas menu: a secondary click on the background the running tool did not take, a
    /// secondary click the tool took to move the view (`CanvasTool::secondary_navigates`: the momentary Hand, whose
    /// secondary drag pans), or the Menu key or Shift+F10.
    pub context: Option<ContextRequest>,
    /// The document distance the view centre moved this pass from a `pan_view`, after the Overscroll clamp.
    pub pan: Option<ViewPan>,
    /// The absolute angle of a Rotate View drag this pass, including its release. A cancelled drag, Escape and
    /// direct edits of a rotation field report none. For Rotate All Windows, an app retains each secondary view's
    /// starting angle while following these updates, restores those angles on [`GesturePhase::Cancel`] (or
    /// [`Self::cancelled`] from [`ToolHost::cancel`]), and discards them on [`GesturePhase::Commit`]. Idle Escape has
    /// no gesture cancellation outcome and stays local.
    pub rotation: Option<f64>,
    /// A valid discrete click of the selected Zoom tool, even when its view is at its limit.
    /// Its direction includes Alt. Not a wheel, command, drag, continuous hold, momentary/stand-in
    /// tool, or a tool the app marked temporary at the press.
    pub zoom_step: Option<ViewZoomStep>,
    /// What a press of the Zoom tool did to [`view`](Self::view) this pass, for an app whose other views follow it
    /// (Zoom All Windows). It comes from the selected Zoom tool and from the Zoom that Cmd or Alt lends the selected
    /// Hand ([`Momentary::hand_selected`](super::Momentary::hand_selected)). Not a wheel, command, continuous hold, a
    /// Zoom held by its own keys, a stand-in, or a tool the app marked temporary at the press. A cancelled drag
    /// reports none: [`GesturePhase::Cancel`] (or [`Self::cancelled`] from [`ToolHost::cancel`]) says so.
    pub zoom: Option<ViewZoom>,
    /// The text of the tip the tool asked for at the pointer ([`ToolContext::tip`]) while it stands: the host shows it
    /// after the tooltip delay; this is the data for automation.
    pub tip: Option<Label>,
    /// URL requests in call order, owned by this result. The caller opens each once through `Cx::open_url` or
    /// `BodyCx::open_url`; an input-free rerun does not replay requests from an earlier pass.
    pub urls: Vec<String>,
    /// Whether this call cancelled a running gesture.
    pub cancelled: bool,
    /// The keys down in this pass, as the tool's [`ToolContext::held`] saw them ([`held`](Self::held)).
    held: keys::HeldKeys,
}

impl ToolHostResponse {
    /// Whether `key` was down in this pass, as the tool's [`ToolContext::held`] saw it: for an app that reads a held
    /// key after the host ran (a modifier-like key that changes what its own overlay shows).
    pub fn held(&self, key: Key) -> bool {
        self.held.contains(key)
    }

    /// Whether `chord` was held in this pass, as the tool's [`ToolContext::held_chord`] saw it: for an app's rebindable
    /// hold read after the host ran. The modifiers of `also` that `chord` lacks may be held too.
    pub fn held_chord(&self, chord: &Chord, also: Mods) -> bool {
        self.held.holds(chord, also)
    }
}

/// Where and how the app opens its canvas menu, from [`ToolHostResponse::context`].
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct ContextRequest {
    /// The pointer on screen, or the view centre for a key.
    pub at: Pos2,
    /// The modifiers held when the secondary button went down, or those held at the key.
    pub mods: Mods,
    /// The momentary tool in effect at the press (a Space-held Hand).
    pub momentary: Option<MomentaryTool>,
    /// How the canvas menu was asked for: by the pointer or by a key.
    pub source: ContextSource,
}

/// How the canvas menu was asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ContextSource {
    /// The secondary button was released.
    Pointer,
    /// The Menu key, Shift+F10 or the accessibility context-menu action.
    Key,
}

/// A pan of the view, from [`ToolHostResponse::pan`].
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct ViewPan {
    /// The document distance the view centre moved.
    pub delta: kurbo::Vec2,
    /// The press's scroll-all-windows choice.
    pub scroll_all: bool,
}

impl ViewPan {
    /// A pan of `delta` document units with the press's `scroll_all` choice.
    pub const fn new(delta: kurbo::Vec2, scroll_all: bool) -> Self {
        ViewPan { delta, scroll_all }
    }
}

/// A valid discrete click of the selected Zoom tool, from [`ToolHostResponse::zoom_step`].
/// The source view may stay at a limit or use its configured minimum-click behavior. Peers step from
/// their own zooms, ranges and centres. This receipt does not select or synchronize peers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct ViewZoomStep {
    /// The direction requested by the click and modifiers: true is out, false is in.
    pub out: bool,
}

/// What a press of the Zoom tool did to the view, from [`ToolHostResponse::zoom`].
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub enum ViewZoom {
    /// One step in or out: a click, or the release of a rectangle drag that zooms out. The view stays when the click
    /// found it at its limit.
    #[non_exhaustive]
    Step {
        /// The direction of the step the press made, the one the source view was asked to take: true is out, false is
        /// in. The selected Zoom tool takes the direction of its zoom-out mode ([`ZoomTool::out`](super::ZoomTool::out)),
        /// which Alt held at the release flips, as its cursor shows; the Zoom that Cmd or Alt lends the Hand keeps the
        /// direction those keys chose at the press. The source view may not move that way (at its limit, or with the
        /// minimum-click toggle), so a view that steps along takes the direction from here.
        out: bool,
    },
    /// A scrub, reported in every pass from its start to its release: the view is the press's view scaled so far.
    Scrub,
    /// The release of a zoom rectangle, which framed a part of the document.
    #[non_exhaustive]
    Rectangle {
        /// The rectangle's middle, in document units.
        center: kurbo::Point,
        /// The rectangle's width and height along the screen, in document units.
        size: kurbo::Size,
        /// Whether the release asked to fill the view, its shorter side meeting the view's edges, instead of fitting
        /// the rectangle in it. It is the request, not the result: the source document's zoom range still clamps the
        /// zoom, so the source view may not fill, and a rectangle that runs onto the pasteboard is reported as
        /// fitting.
        fill: bool,
    },
}

/// A key whose hold at a press makes the host run a stand-in tool, from [`ToolHost::stand_in`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum StandInKey {
    /// The platform command key.
    Command,
    /// The Alt key.
    Alt,
}

#[derive(Clone, Copy, Debug)]
struct Active {
    /// The gesture's id, from `runtime::edit::next_gesture_id` when the tool claimed the press.
    id: GestureId,
    last: ToolPointer,
    /// The tool has had a `drag` call in this gesture.
    dragged: bool,
    /// The stand-in the gesture runs with, latched at the press until the gesture ends; `None` is the selected tool.
    stand_in: Option<StandInKey>,
    /// The momentary tool in effect at the press, which the gesture keeps. The canvases of an app share one momentary
    /// set, so the set's own last tool may be another canvas's.
    momentary: Option<MomentaryTool>,
    /// The modifiers held at the press: only a plain drag of the selected tool is handed to a stand-in that takes over.
    mods: Mods,
    /// The app supplied a temporary selected tool at the press (for example a held tool letter).
    temporary_tool: bool,
    /// The tool handed the gesture's content to a drag session ([`ToolContext::start_drag`]): the host starts one per
    /// gesture and ends it with the gesture.
    started: bool,
}

/// A secondary press the selected tool refused, or one the tool took to move the view
/// (`CanvasTool::secondary_navigates`): what its menu request carries when it comes up as a click.
#[derive(Clone, Copy, Debug)]
struct SecondaryPress {
    /// The modifiers held when the button went down.
    mods: Mods,
    /// The momentary tool in effect at the press.
    momentary: Option<MomentaryTool>,
}

/// What the host keeps between passes, in a session slot keyed by the canvas's id.
#[derive(Clone, Default)]
struct HostState {
    gesture: Option<Active>,
    /// The open press was refused, ignored or finished whole: its later phases are not the tool's.
    spent: bool,
    /// The keys the tool claimed at the end of the last pass.
    claims: ToolClaims,
    /// A momentary tool ran in the last pass, so `claims` are its own: in the pass where one starts, the claims of the
    /// tool it replaces are not its to take.
    claims_from_momentary: bool,
    /// The keys held at the end of the last pass for the tool a momentary one stood in for. The tool gets them when the
    /// momentary tool ends in the pass that brings them; while a momentary tool runs, or after
    /// [`ToolHost::switch_from`], nobody does.
    kept_claims: ToolClaims,
    /// The canvas of the last pass, for [`ToolHost::cancel`] outside a pass.
    rect: Option<Rect>,
    space: Option<CanvasSpace>,
    /// The command instances around the canvas in the last pass: a dialog's canvas takes its momentary commands there.
    around: commands::CommandChain,
    /// The view on screen at the end of the last pass (including a non-eased view the tool itself set): a different
    /// view in this pass updates a held drag under a still pointer.
    drawn_view: Option<CanvasView>,
    /// The view a tool set while [`ToolHost::cancel`] ended its gesture outside a pass: the next pass reports it.
    cancelled_view: Option<CanvasView>,
    /// The viewport the canvas last ran in: where [`ToolHost::inject`] sends its input.
    viewport: ViewportId,
    /// The pass clock of the last pass that was not a measuring pass: an autoscroll moves by the time since.
    time: Option<f64>,
    /// The open secondary press the tool refused or took to move the view: its release asks for the canvas menu when
    /// it is a click.
    secondary: Option<SecondaryPress>,
    /// The modifiers of the latest secondary press: the menu a right-click during a gesture asks for carries them.
    secondary_mods: Option<Mods>,
    /// The tip the tool's last hover asked for: the tool answers again only when the pointer moves, so it stands
    /// while the pointer rests, until a press, a gesture or the pointer leaving drops it.
    tip: Option<Tooltip>,
    /// The box the running gesture's last press or drag asked for (its hud, its readout) and the lines and measures
    /// it marked: a pass with neither, where the pointer rested or something else repainted, shows them again, so they
    /// do not blink out between moves.
    gesture_box: Option<GestureBox>,
    /// A press ran since the last hover: the next resting pass hovers at the pointer even when it did not move, so the
    /// tool answers again for where the pointer rests and the tip the press dropped comes back.
    rehover: bool,
    /// A `Removed` cancel ended the gesture while its drag session ran on, with the count of sessions started on the
    /// context then: [`ToolHost::cancel`] ends that session while no later one has started.
    detached_session: Option<u64>,
    /// How many eases the canvas's tools asked for: the next one's number, which tells it from every earlier one.
    eases: u64,
    /// The viewport and pass number in which `ToolHost::run` last ran for this canvas (pass numbers count per viewport).
    last_pass: Option<(ViewportId, u64)>,
}

/// The rows a gesture's press or drag asked to show beside the pointer, and the snap lines and measures it marked.
#[derive(Clone, Debug, Default)]
struct GestureBox {
    hud: Option<HudRequest>,
    readout: Option<Vec<(Label, String)>>,
    snapped: Vec<SnapLine>,
    measures: Vec<Measure>,
}

/// The gesture's box stands between its moves: a pass whose press or drag `answered` keeps what it asked for, one with
/// neither shows the last box again. The lines and measures in `lines` (the last press or drag call's, see
/// [`Run::mark_gesture_lines`]) stand the same way. All of it ends with the gesture.
fn keep_gesture_box(state: &mut HostState, requests: &mut ToolRequests, answered: bool, lines: Option<GestureLines>) {
    if state.gesture.is_none() {
        state.gesture_box = None;
        return;
    }
    let shown = state.gesture_box.get_or_insert_default();
    if answered || requests.hud.is_some() || requests.readout.is_some() {
        shown.hud.clone_from(&requests.hud);
        shown.readout.clone_from(&requests.readout);
    } else {
        requests.hud.clone_from(&shown.hud);
        requests.readout.clone_from(&shown.readout);
    }
    match lines {
        Some(GestureLines { snapped, measures }) => {
            shown.snapped = requests.snapped.get(snapped).unwrap_or_default().to_vec();
            shown.measures = requests.measures.get(measures).unwrap_or_default().to_vec();
        }
        None => {
            requests.snapped.extend_from_slice(&shown.snapped);
            requests.measures.extend_from_slice(&shown.measures);
        }
    }
}

/// Applies what a tool asked for in a cancel made outside the canvas's run ([`ToolHost::cancel`],
/// [`ToolHost::switch_from`]): a view it put back lands in the canvas's next run, and its announcements are said as a
/// run says them. Returns its URL requests, in call order.
fn apply_cancel_requests(ctx: &Context, canvas: Id, requests: ToolRequests) -> Vec<String> {
    if let Some(view) = requests.view {
        with_session(ctx, state_id(canvas), |state: &mut HostState| state.cancelled_view = Some(view));
        frame::request_repaint(ctx);
    }
    for (text, politeness) in requests.announce {
        access::announce(ctx, text, politeness);
    }
    requests.urls
}

fn state_id(canvas: Id) -> Id {
    global("craft-ui tool host", canvas)
}

/// Whether a primary press made with `mods` held goes to the stand-in `stand` and is navigation: the selected tool
/// does not take it, so the host offers it to the stand-in (`Run::begin`), which takes it and changes only the view.
/// Publishes the momentary commands around the canvas `canvas`, enabled while the host runs a momentary set.
fn publish_momentary(ctx: &Context, canvas: Id, around: &commands::CommandChain, enabled: bool) {
    for command in MomentaryCommands::ALL {
        let state = commands::CommandState::new().enabled(enabled);
        commands::publish_around(ctx, canvas, around, &command.into(), state);
    }
}

/// Notes the presses navigation takes in `rect`: with a momentary tool in effect, all of them when it only moves the
/// view; otherwise those of the held keys whose stand-ins (`(alt, command)`) navigate for the selected tool.
fn note_navigation_holds(
    ctx: &Context,
    rect: Rect,
    momentary: bool,
    view_only: bool,
    selected: &dyn CanvasTool,
    (alt, command): (Option<&dyn CanvasTool>, Option<&dyn CanvasTool>),
) {
    if momentary {
        if view_only {
            overlay::note_navigation(ctx, rect, overlay::NavigationHold::Nothing);
        }
        return;
    }
    let alt_navigates = stand_in_navigates(selected, alt, Mods::ALT);
    let command_navigates = stand_in_navigates(selected, command, Mods::CMD);
    if alt_navigates {
        overlay::note_navigation(ctx, rect, overlay::NavigationHold::Alt);
    }
    if command_navigates {
        overlay::note_navigation(ctx, rect, overlay::NavigationHold::Command);
    }
}

fn stand_in_navigates(selected: &dyn CanvasTool, stand: Option<&dyn CanvasTool>, mods: Mods) -> bool {
    !selected.takes(PointerButton::Primary, mods) && stand.is_some_and(|tool| tool.view_only() && tool.takes(PointerButton::Primary, mods))
}

/// Whether [`ToolHost::run`] ran for `canvas` in the current pass.
pub(super) fn ran_in_pass(ctx: &Context, canvas: Id) -> bool {
    let Some(pass) = frame::running(ctx) else { return false };
    with_session(ctx, state_id(canvas), |slot: &mut HostState| slot.last_pass == Some((pass.viewport, pass.pass_nr)))
}

/// Whether `canvas` stopped running while its window went on: the window has had more than one pass since the last one
/// the canvas's host ran in. A canvas that never ran, or whose window stands still, has not stopped.
fn stopped_running(ctx: &Context, canvas: Id) -> bool {
    let last = with_session(ctx, state_id(canvas), |slot: &mut HostState| slot.last_pass);
    last.is_some_and(|(viewport, pass_nr)| ctx.cumulative_pass_nr_for(viewport) > pass_nr + 1)
}

/// Whether the key of a stand-in is held in `mods`.
fn held_at(key: StandInKey, mods: Mods) -> bool {
    match key {
        StandInKey::Command => mods.cmd,
        StandInKey::Alt => mods.alt,
    }
}

/// The tool the host runs for `tool`, the momentary tool in effect: the set's Hand or Zoom, else `selected`.
fn run_as<'t>(set: Option<&'t mut Momentary>, tool: Option<MomentaryTool>, selected: &'t mut dyn CanvasTool) -> &'t mut dyn CanvasTool {
    match set {
        Some(set) => set.run_as(tool, selected),
        None => selected,
    }
}

/// The momentary command the keys injected input holds with no key event (`holds`) run with `mods`: the keymap's
/// command for a key with the pass's modifiers, else for the key alone, since modifiers pressed after a momentary key
/// still count.
fn held_momentary(ctx: &Context, canvas: Id, around: &commands::CommandChain, holds: &[Key], mods: Mods) -> Option<MomentaryCommands> {
    holds.iter().find_map(|key| {
        [mods, Mods::NONE]
            .into_iter()
            .find_map(|mods| commands::bound_around::<MomentaryCommands>(ctx, canvas, around, &Chord::new(mods, *key), None))
    })
}

/// What the key that started the current hold (`start`) runs with `mods`, with the modifiers that made it so: `None` for
/// the command its press fired, else the modifiers and the momentary command, if any. `last` is the answer before. The
/// key is read in the keymap its press matched in, so a keymap change during the hold leaves the hold's tools as they
/// were, and without the `canvasHand` keys that the hold itself makes active, so its answer stays the same while the
/// modifiers do.
///
/// A double press, and the modifiers of the starting key event, keep the command the press fired. Other modifiers run
/// the chord's momentary command. When the chord runs none, a modifier added to a chord that ran one changes nothing; once
/// a modifier of that chord goes up, the key runs the press's command if the press's modifiers are all down, else what
/// the key alone runs.
fn rebound_momentary(
    ctx: &Context,
    canvas: Id,
    around: &commands::CommandChain,
    start: &commands::HeldDown,
    last: Option<(Mods, Option<MomentaryCommands>)>,
    mods: Mods,
) -> Option<(Mods, Option<MomentaryCommands>)> {
    let held_mods = start.mods;
    if start.double || mods == held_mods {
        return None;
    }
    let bound = |mods| commands::bound_around::<MomentaryCommands>(ctx, canvas, around, &Chord::new(mods, start.bound), Some(start));
    if let Some(command) = bound(mods) {
        return Some((mods, Some(command)));
    }
    let platform = craft_keymap::egui::platform(ctx);
    let within = |part: Mods, whole: Mods| {
        let (part, whole) = (part.effective(platform), whole.effective(platform));
        (!part.cmd || whole.cmd) && (!part.ctrl || whole.ctrl) && (!part.alt || whole.alt) && (!part.shift || whole.shift)
    };
    // The press's own modifiers, all down again, are nearer to `mods` than a chord with only some of them.
    let nearer = |at: Mods| within(at, mods) && !(within(at, held_mods) && within(held_mods, mods));
    if let Some(last) = last.filter(|(at, _)| *at != mods && nearer(*at)) {
        return Some(last);
    }
    if within(held_mods, mods) { None } else { Some((mods, bound(Mods::NONE))) }
}

/// Ends a key's held command once neither the board nor the press that started it holds it down. While the board holds
/// it, notes the board's press as the one that started it, so a keymap change during the hold does not end it. A key let go
/// and pressed again while the canvas did not run is another press, whatever it runs now. A hold the board never named
/// falls back to the command's bound keys.
///
/// A hold that began in another window ends here only once the board and that window have let its key go, or the window
/// is closed: this window never sees the key, and the canvas that took the press may be gone.
fn release_when_up(ctx: &Context, at: Id, around: &commands::CommandChain, down: &keys::HeldKeys, momentary: &mut Momentary) {
    let Some(held) = momentary.key_held() else {
        return;
    };
    if let Some(start) = commands::held_down(ctx, at, around, &held) {
        momentary.note_start(start);
        return;
    }
    let elsewhere = momentary.held_elsewhere(WindowHost::of(ctx).current());
    if elsewhere.is_some_and(|place| commands::held_down(ctx, place.canvas, &place.around, &held).is_some()) {
        return;
    }
    let there = elsewhere.map(|place| keys::held_in(ctx, place.viewport));
    let is_down = |key: Key| there.as_ref().map_or_else(|| down.contains(key), |there| there.contains(&key));
    let up = match momentary.held_start() {
        Some(start) => {
            let again = keys::press_in(ctx, start.viewport, start.key).is_some_and(|press| Some(press) != start.press);
            again || !is_down(start.key)
        }
        None => !commands::bindings(ctx, &commands::CommandRef::from(held))
            .iter()
            .any(|binding| binding.trigger.chord().is_some_and(|chord| is_down(chord.key))),
    };
    if up {
        momentary.fired(held, FirePhase::Release);
    }
}

/// The momentary commands fired for the canvas `canvas` since the last pass.
fn fired_momentary<'a>(
    ctx: &'a Context,
    canvas: Id,
    around: &'a commands::CommandChain,
) -> impl Iterator<Item = (MomentaryCommands, commands::Fired)> + 'a {
    std::iter::from_fn(move || commands::take_around::<MomentaryCommands>(ctx, canvas, around))
}

/// Takes the pass's momentary commands and key state into `momentary`, and tells the board what the held key runs. Returns
/// what the held keys run with `mods`, as [`Momentary::tool_holding`] takes it. `holds` are the keys injected input holds
/// with no key event, `down` every key held.
fn follow_held_keys(
    ctx: &Context,
    canvas: Id,
    around: &commands::CommandChain,
    momentary: &mut Momentary,
    (holds, down): (&[Key], &keys::HeldKeys),
    mods: Mods,
    in_gesture: bool,
) -> Option<Option<MomentaryCommands>> {
    let viewport = WindowHost::of(ctx).current();
    for (command, event) in fired_momentary(ctx, canvas, around) {
        let key = event.source == FireSource::Key;
        // One of two keys that hold the same command went up: the other one still holds it.
        if key
            && event.phase == FirePhase::Release
            && momentary.key_held() == Some(command)
            && commands::held_down(ctx, canvas, around, &command).is_some()
        {
            continue;
        }
        momentary.fired_by(command, event.phase, key);
        if key && event.phase != FirePhase::Release {
            momentary.note_place(|| HoldPlace { viewport, canvas, around: around.clone() });
        }
    }
    release_when_up(ctx, canvas, around, down, momentary);
    commands::follow_held::<MomentaryCommands>(ctx, canvas, around, Some(held_runs));
    // `mods` are this window's: what the modifiers make of a hold in another window is for the canvases there to say,
    // except for the canvas that took the press, which follows the modifiers of the window the key is down in. That
    // window may show no canvas to say it, and no other canvas reads them. Once the canvas that took the press has
    // stopped running, every canvas reads them, as nothing else would.
    let mods_of_hold = match momentary.held_elsewhere(viewport) {
        None => Some(mods),
        Some(place) if place.canvas == canvas || stopped_running(ctx, place.canvas) => Some(pointer::mods_in(ctx, place.viewport)),
        Some(_) => None,
    };
    if let Some(mods) = mods_of_hold {
        let rebound = momentary.held_start().and_then(|start| rebound_momentary(ctx, canvas, around, start, momentary.rebound(), mods));
        momentary.set_rebound(rebound);
    }
    let rebound = momentary.rebound();
    // A drag keeps its tool, so it keeps the keys of that tool's command too, until it ends.
    if !in_gesture {
        note_held_key(ctx, canvas, around, momentary);
    }
    held_momentary(ctx, canvas, around, holds, mods).map(Some).or(rebound.map(|(_, command)| command))
}

/// Tells the board which held key follows the modifiers, the one that started the current hold, and what it runs. A
/// command the app fired itself takes over from every held key, so none follows them then.
fn note_held_key(ctx: &Context, canvas: Id, around: &commands::CommandChain, momentary: &Momentary) {
    commands::note_held_runs(ctx, canvas, around, momentary.held_start().map(|start| start.key), momentary.rebound());
}

/// [`rebound_momentary`] by command id, for the keys the command board matches before the canvas's next pass
/// ([`commands::FollowHeld`]). While a drag runs, the held key keeps what it ran when the drag began.
fn held_runs(
    ctx: &Context,
    canvas: Id,
    around: &commands::CommandChain,
    start: Option<&commands::HeldDown>,
    last: commands::HeldRuns,
    mods: Mods,
) -> commands::HeldRuns {
    if with_session(ctx, state_id(canvas), |slot: &mut HostState| slot.gesture.is_some()) {
        return last;
    }
    let command = |id| MomentaryCommands::ALL.into_iter().find(|command| command.id() == id);
    let last = last.map(|(at, id)| (at, id.and_then(command)));
    rebound_momentary(ctx, canvas, around, start?, last, mods).map(|(at, command)| (at, command.map(CommandSet::id)))
}

/// Space for canvas controls, sampled from the same real and injected held keys as `ToolContext::held`.
pub(super) fn space_held(ctx: &Context) -> bool {
    keys::held(ctx).contains(&Key::Space)
}

/// The tool input a canvas publishes to its body.
#[derive(Clone, PartialEq, crate::contract::MemoProps)]
#[memo_props(every_pass = "a context the canvas rebuilds each pass")]
struct InToolPass(Option<ToolPass>);

impl EnvValue for InToolPass {
    const KEYED_WHEN_READ: bool = true;

    fn root() -> Self {
        InToolPass(None)
    }
}

/// Publishes the canvas's tool input of this pass (none in a measuring run) to its body.
pub(super) fn publish(values: &mut AppValues, pass: Option<ToolPass>) {
    values.set(InToolPass(pass));
}

/// The tool input of the innermost `Canvas` around the body, for [`ToolHost::run`]; `None` outside a canvas and in a
/// measuring run, where no host runs.
pub fn tool_pass(env: &EnvView<'_>) -> Option<ToolPass> {
    env.get::<InToolPass>().0
}

/// The on-canvas tool host. Built each pass, run once in the canvas's body with the canvas's pass and the tool.
#[derive(Default)]
pub struct ToolHost<'m> {
    disabled: bool,
    temporary_tool: bool,
    momentary: Option<&'m mut Momentary>,
    navigates: bool,
    command_stand_in: Option<&'m mut (dyn CanvasTool + 'm)>,
    alt_stand_in: Option<&'m mut (dyn CanvasTool + 'm)>,
    smart_guide_color: Option<DataColor>,
}

impl<'m> ToolHost<'m> {
    /// A host that runs the tool of the canvas whose output it is given; the canvas's id keys its state.
    pub fn new() -> Self {
        ToolHost::default()
    }

    /// Whether the host runs the tool. A disabled host cancels a running gesture and delivers nothing, and ends the
    /// drag session a `CancelReason::Removed` cancel left running on its canvas, with no gesture running too; the press
    /// it was disabled during stays spent, so enabling the host mid-press starts no gesture.
    #[must_use]
    pub fn enabled(mut self, enabled: bool) -> Self {
        self.disabled = !enabled;
        self
    }

    /// The app supplied a temporary tool (for example from its spring-loaded tool selection).
    /// This semantic origin is latched with a press; no key polling or release-time reread is
    /// needed. It only suppresses the Zoom receipts, [`zoom_step`](ToolHostResponse::zoom_step) and
    /// [`zoom`](ToolHostResponse::zoom) (scrubs, rectangles and steps, also from a Zoom the Hand lends), not the tool's behavior.
    #[must_use]
    pub fn temporary_tool(mut self, temporary: bool) -> Self {
        self.temporary_tool = temporary;
        self
    }

    /// Runs the momentary tools of `momentary` in place of the selected tool while their keys are held (Space: Hand;
    /// with Cmd or Alt: Zoom). A gesture keeps the tool it began with, and a flick released with the momentary Hand
    /// keeps gliding after the key comes up. `run` feeds the set the [`MomentaryCommands`](super::MomentaryCommands)s fired
    /// for the canvas (the canvas, or the instance of the `canvasView` scope around it, such as a full-window
    /// dialog); the app passes the set and nothing else. Without a momentary set (`momentary` not called), `run` still
    /// takes and drops [`MomentaryCommands`](super::MomentaryCommands) under [`MomentaryKeys::Taken`](super::MomentaryKeys::Taken).
    /// To let Space and the other momentary keys reach the next binding instead, set
    /// [`MomentaryKeys::PassedOn`](super::MomentaryKeys::PassedOn) on the canvas
    /// ([`Canvas::momentary_keys`](super::Canvas::momentary_keys)), around a subtree (`with_env`), or app-wide
    /// (`RootEnv::values`).
    #[must_use]
    pub fn momentary(mut self, momentary: &'m mut Momentary) -> Self {
        self.momentary = Some(momentary);
        self
    }

    /// Whether the pointer of this pass navigates instead of using the tool: a press then runs the momentary Hand of
    /// [`momentary`](Self::momentary), latched for its gesture, whatever tool is selected or key is held. The host
    /// says so for the input its platform reports, such as a finger once a pen has been seen (palm rejection);
    /// without a momentary set it changes nothing.
    #[must_use]
    pub fn navigates(mut self, navigates: bool) -> Self {
        self.navigates = navigates;
        self
    }

    /// The tool a press runs when `key` is held at the press and the selected tool does not take it, latched for the
    /// gesture. Order: `Momentary` first, then Command, then Alt.
    #[must_use]
    pub fn stand_in(mut self, key: StandInKey, tool: &'m mut (dyn CanvasTool + 'm)) -> Self {
        match key {
            StandInKey::Command => self.command_stand_in = Some(tool),
            StandInKey::Alt => self.alt_stand_in = Some(tool),
        }
        self
    }

    /// The user's Smart Guide colour; `None` is the guides' own `data.magenta`.
    #[must_use]
    pub fn smart_guide_color(mut self, color: Option<DataColor>) -> Self {
        self.smart_guide_color = color;
        self
    }

    /// Delivers the pass's pointer and key events to `tool`, paints it over the canvas, and paints the readout it
    /// asked for beside the pointer.
    ///
    /// The host runs in the canvas's body on the [`ToolPass`] the canvas published there ([`tool_pass`]): after the
    /// body's canvas controls, so their parts take a press first and their reports of this pass reach the tool, and
    /// before the body's picture, so the picture shows what this pass's press and moves did. There is none in a
    /// measuring run, so the host and what the app does with its response never run in one.
    pub fn run(self, ui: &Ui, pass: &ToolPass, tool: &mut dyn CanvasTool) -> ToolHostResponse {
        let ctx = ui.ctx().clone();
        let ToolHost { disabled, temporary_tool, mut momentary, navigates, mut command_stand_in, mut alt_stand_in, smart_guide_color } = self;
        let env = Env::of(ui);
        let key = state_id(pass.id);
        let mut state = with_session(&ctx, key, |slot: &mut HostState| slot.clone());
        let cancelled_view = state.cancelled_view.take();
        let space = pass.space;
        let view_moved = state.drawn_view.is_some() && space.map(|space| space.view) != state.drawn_view;
        let viewport = WindowHost::of(&ctx).current();
        // The keys injected input holds with no key event are down for the pass, and run their momentary command
        // through the keymap as the window's keys fire it.
        let holds = WindowHost::of(&ctx).injected_holds(viewport);
        let down = keys::held_keys(&ctx);
        let caps = lock_keys::caps_lock(&ctx);
        let rect = pass.rect;
        let input = pointer::frame(&ctx);
        // Under `MomentaryKeys::PassedOn` the momentary keys are the canvas's only while the host runs a momentary set;
        // elsewhere they are disabled, so the board passes their keys on to the next binding (a monitor's Space plays).
        if pass.momentary_keys == super::MomentaryKeys::PassedOn {
            publish_momentary(&ctx, pass.id, env.view().command_chain(), momentary.is_some());
        }
        let gesture_tool = state.gesture.map(|active| active.momentary);
        let in_gesture = gesture_tool.is_some();
        let momentary_tool = match momentary.as_deref_mut() {
            Some(momentary) => {
                let keys = follow_held_keys(&ctx, pass.id, env.view().command_chain(), momentary, (&holds, &down), input.mods, in_gesture);
                // The modifiers of the window the hold began in, so every canvas shows one tool.
                let mods = momentary.held_elsewhere(viewport).map_or(input.mods, |place| pointer::mods_in(&ctx, place.viewport));
                gesture_tool.unwrap_or_else(|| momentary.tool_holding(keys, navigates, mods, false))
            }
            None => {
                fired_momentary(&ctx, pass.id, env.view().command_chain()).for_each(drop);
                commands::follow_held::<MomentaryCommands>(&ctx, pass.id, env.view().command_chain(), None);
                None
            }
        };
        // The held Hand makes the keys of its scope work (`MomentaryCommands::Hand`): a key hold with the Hand in effect.
        let hand_held = momentary_tool == Some(MomentaryTool::Hand) && momentary.as_deref().is_some_and(|set| set.held().is_some());
        let (view_only, takes_primary) = {
            let active = run_as(momentary.as_deref_mut(), momentary_tool, &mut *tool);
            (active.view_only(), active.takes(PointerButton::Primary, input.mods))
        };
        if view_only {
            sampler::pass_tool_gesture(&ctx, pass.id, CanvasGesture::PRIMARY);
        }
        // A momentary tool takes the next press anywhere on the canvas, over the session members on its body.
        pointer::withhold_members(&ctx, pass.id, momentary_tool.is_some());
        // The presses navigation takes here, which a layer that closes on a press beside it leaves alone.
        if !disabled {
            let stand_ins = (alt_stand_in.as_deref(), command_stand_in.as_deref());
            note_navigation_holds(&ctx, rect, momentary_tool.is_some(), view_only, &*tool, stand_ins);
        }
        let mut run = Run {
            selected: &mut *tool,
            temporary_tool,
            set: momentary.as_deref_mut(),
            command: command_stand_in.as_deref_mut(),
            alt: alt_stand_in.as_deref_mut(),
            lent: None,
            stand_ins: momentary_tool.is_none(),
            momentary: momentary_tool,
            space,
            view_moved,
            tool_moved_view: false,
            drag_saw_view: false,
            view_target: pass.scroll_bounds,
            navigation: pass.navigation,
            canvas: pass.id,
            kind: input.kind,
            verified_kind: input.verified_kind,
            slop: input.slop,
            down: &down,
            caps,
            rect,
            mods: input.mods,
            time: input.time,
            ctx: &ctx,
            env: &env,
            snap: pass.snap.as_ref(),
            state: &mut state,
            response: ToolHostResponse::default(),
            drag_past_edge: None,
            requests: ToolRequests::default(),
            cancelled: false,
            ending: None,
            hover_scrolls: false,
            pending_drag: None,
            ended_session: false,
            release_mods: false,
            hovered: false,
            answered: false,
            gesture_lines: None,
        };
        run.each_pass_lent();
        run.each_pass_own(hover_pointer(&input, pass.press));
        run.lend(hover_pointer(&input, pass.press), takes_primary);
        run.glide(pass);
        if disabled {
            run.cancel(CancelReason::Dismissed);
            run.state.spent |= pass.press.phase.is_press();
            run.keep_secondary_mods(&input);
        } else {
            // A canvas without a view hands its wheel share to the tool, and one with a view the modified share the tool
            // claims (`ToolClaims::modified_wheel`), before the pointer events of the pass. The canvas took the share,
            // so nothing else reads it: a tool that answers false leaves it unused.
            if let Some(wheel) = pass.wheel {
                let pointer = wheel.at.unwrap_or_else(|| rect.center());
                run.call(None, |tool, cx| {
                    cx.invert_wheel_zoom = pass.navigation.invert_wheel_zoom;
                    tool.wheel(&wheel, pointer, cx)
                });
            }
            run.phase(&pass.press, &input);
            run.hover_outside(pass.id, &pass.press, &input);
            run.keys(&ctx, pass.id, env.direction.is_rtl());
            run.menu_key();
        }
        // Pass-clock drag scrolling follows a held gesture. Release can still scroll on its own pointer event.
        if run.state.gesture.is_some() {
            run.response.past_edge = run.drag_past_edge.or(run.response.past_edge);
        }
        let runs_here = run.runs_here();
        let Run {
            mut response, mut requests, momentary: momentary_tool, lent, hovered, answered, gesture_lines, tool_moved_view, drag_saw_view, ..
        } = run;
        response.rotation = requests.rotation.filter(|_| !response.cancelled);
        keep_gesture_box(&mut state, &mut requests, answered, gesture_lines);
        // The drag ended in this pass: the keys of the next frame are matched before the next pass.
        if in_gesture
            && state.gesture.is_none()
            && let Some(momentary) = momentary.as_deref()
        {
            note_held_key(&ctx, pass.id, env.view().command_chain(), momentary);
        }
        let before = space.map(|space| space.target());
        if let Some(past) = response.past_edge {
            let step = frame_step(input.time - state.time.unwrap_or(input.time));
            response.scroll = Some(Autoscroll::step(past, step as f32));
        }
        state.time = Some(input.time);
        if response.view.is_none() {
            response.view = cancelled_view;
        }
        let mut drawn_view = space.map(|space| space.view);
        // A tool's view goes through the canvas's clamp, and its ease through the canvas's one zoom ease; a view that
        // jumps stops that ease.
        if let Some(view) = response.view.as_mut() {
            *view = pass.clamped(*view, requests.pan.is_some() && before.is_some_and(|before| before.center != view.center));
            if let (Some(scroll_all), Some(before)) = (requests.pan, before) {
                response.pan = Some(ViewPan::new(view.center - before.center, scroll_all));
            }
            let steer = match (requests.ease, pass.space) {
                // A tool's ease is the Zoom tool's click: a zoom step.
                (Some(ease), Some(drawn)) => Steer::Ease { from: drawn.view, anchor: ease.anchor, token: Some(ease.token), step: true },
                _ => Steer::Stop,
            };
            zoom_motion::steer(&ctx, pass.id, steer);
            if (tool_moved_view || drag_saw_view)
                && requests.ease.is_none()
                && let Some(mut next) = space
            {
                next.set_view(*view);
                drawn_view = Some(next.view);
            }
        }
        // The canvas's own view, when no tool moved the view: the app copies one view from the host.
        if response.view.is_none() {
            response.view = pass.view;
        }
        let phase = pass.press.phase;
        let over = phase.is_press() || matches!(phase, PressPhase::Hover) || state.gesture.is_some();
        let current = state.gesture.map(|active| active.last).or_else(|| over.then(|| hover_pointer(&input, pass.press)).flatten());
        let over_target = state.gesture.is_some_and(|active| active.started) && drag::mark(&ctx).is_some();
        let context = || {
            let cx = ToolContext::new(rect, space)
                .pointer_motion(pointer::with_pass_pointer(&ctx, |pass| pass.moved))
                .pointer(current)
                .over_target(over_target)
                .mods(input.mods)
                .time(input.time)
                .slop(input.slop)
                .down(&down)
                .caps_lock(caps)
                .gesture(state.gesture.map(|active| active.id))
                .env(&env)
                .in_pass(&ctx);
            match pass.snap.as_ref() {
                Some(snap) => cx.snapping(snap),
                None => cx,
            }
        };
        // A tool that keeps the keyboard has something open (a lasso's outline). While a momentary tool runs in its place
        // the outline stays on screen and in the accessibility tree, and its keys stay from the app's shortcuts, except
        // those the held Hand's scope binds.
        let kept = (!disabled && momentary_tool.is_some() && tool.claims().keyboard).then(|| {
            paint_tool(ui, &env, &*tool, context(), true);
            (tool.claims(), tool.access(&context()))
        });
        let (kept_claims, kept_access) = kept.unwrap_or_default();
        let runs_momentary = momentary.is_some();
        // The tool of hover, cursor, paint and claims: the one the running gesture latched, else the stand-in lent for
        // the held key, else the momentary tool in effect, else the selected tool.
        let in_effect: &dyn CanvasTool = run_as(momentary, momentary_tool, &mut *tool);
        let effective: &dyn CanvasTool = match state.gesture.map_or(lent, |active| active.stand_in) {
            Some(StandInKey::Command) => command_stand_in.as_deref().unwrap_or(in_effect),
            Some(StandInKey::Alt) => alt_stand_in.as_deref().unwrap_or(in_effect),
            None => in_effect,
        };
        paint_tool(ui, &env, effective, context(), runs_here);
        // The tip stands while the pointer rests on the background with no gesture running; each hover answers anew.
        let resting = matches!(phase, PressPhase::Hover) && state.gesture.is_none() && !disabled;
        if hovered {
            state.tip = requests.tip;
        }
        if !resting {
            state.tip = None;
        }
        let tip_at = current.filter(|_| resting).map(|pointer| pointer.pos);
        tooltip::at_pointer(ui, pass.id, state.tip.as_ref(), tip_at, phase.is_press() || state.gesture.is_some());
        response.tip = state.tip.as_ref().map(|tip| tip.spec().text.clone());
        if pass.snap.as_ref().is_some_and(|snap| snap.options().smart_guides) {
            paint_smart_lines(ui, &env, space, &requests.snapped, &requests.measures, smart_guide_color);
        }
        response.snapped = requests.snapped;
        response.measures = requests.measures;
        let cx = context();
        // A disabled host delivers no key, so it holds none from the app.
        state.claims = if disabled { ToolClaims::NONE } else { effective.claims() };
        state.claims_from_momentary = momentary_tool.is_some();
        if let Some(access) = effective.access(&cx).or(kept_access) {
            report_access(&ctx, pass, (rect, ui.clip_rect()), &access, state.claims.nudges);
        }
        if over {
            let wanted = effective.cursor(&cx);
            // A tip outline is a mark on the canvas: it shows inside the view, on the canvas's layer.
            let view = space.map_or(rect, |space| space.view.rect).intersect(rect);
            cursor::request_within(&ctx, wanted.clone(), CursorPriority::Tool, cursor::CursorRegion::new(ui.layer_id(), view));
            response.cursor = Some(wanted);
        }
        response.readout = show_readout(&ctx, &env, current.map(|pointer| pointer.pos), requests.hud, requests.readout);
        if requests.repaint {
            frame::request_repaint(&ctx);
        }
        for (text, politeness) in requests.announce {
            access::announce(&ctx, text, politeness);
        }
        // Requests belong to this run; a rerun starts with an empty queue and receives no frame events.
        response.urls = requests.urls;
        response.held = down.clone();
        state.kept_claims = kept_claims;
        // The kept tool's keys that the Hand's scope binds stay out of the claims, so they run their commands.
        let hand_keys = if hand_held && kept_claims != ToolClaims::NONE { hand_scope_chords(&ctx) } else { Vec::new() };
        hold_keys(&ctx, pass.id, [state.claims, state.kept_claims], runs_momentary, state.gesture.is_some(), &hand_keys);
        state.rect = Some(rect);
        state.space = space;
        state.around = env.view().command_chain().clone();
        state.drawn_view = drawn_view;
        state.viewport = viewport;
        state.last_pass = frame::running(&ctx).map(|pass| (pass.viewport, pass.pass_nr));
        with_session(&ctx, key, |slot: &mut HostState| *slot = state);
        response
    }

    /// Hands an automation input for the canvas `canvas` ([`ToolPass::id`]) to the window host's injected
    /// input of the viewport the canvas last ran in, behind the input injected before it; it runs one step per pass.
    /// A press, move or release is the pointer's own event with the pen's reading, so it reaches the tool through the
    /// canvas's press as a hand's would. A key is held from the pass of its [`ToolInput::hold`] to the pass of its
    /// [`ToolInput::let_go`], so one lane orders the keys against the pointer; a held key that the keymap binds to a
    /// [`MomentaryCommands`](super::MomentaryCommands) command runs that momentary tool while it is down, as the real
    /// key does (a held Space pans with the Hand). [`WindowHost::injected_idle`] turns true once the last step's pass
    /// ran.
    pub fn inject(ctx: &Context, canvas: Id, input: ToolInput) {
        let viewport = with_session(ctx, state_id(canvas), |state: &mut HostState| state.viewport);
        let host = WindowHost::of(ctx);
        match input {
            ToolInput::Down { button, pos, sample, mods } => {
                host.inject_pointer(viewport, InjectedPointer::down(button, pos, mods, sample));
            }
            ToolInput::Move { pos, sample, mods, rest } => host.inject_pointer(viewport, InjectedPointer::move_resting(pos, mods, sample, rest)),
            ToolInput::Up { pos, mods } => host.inject_pointer(viewport, InjectedPointer::up(pos, mods)),
            ToolInput::Click { button, pos, count, mods } => host.inject_click(viewport, pos, button, count, mods, false),
            ToolInput::Hold { key } => host.inject_hold(viewport, key),
            ToolInput::LetGo { key } => host.inject_let_go(viewport, key),
        }
    }

    /// Ends the gesture in progress on the canvas `canvas` now, without a commit (the app switched tools or
    /// documents, a modal opened). Build the host as for [`ToolHost::run`], with the same stand-ins and momentary
    /// set: it cancels the gesture with the tool that holds it, picked as the pass picks it (the stand-in or
    /// momentary tool the press latched, else `selected`). Call it before the app replaces its tools; it runs against
    /// the canvas of the last pass. Returns whether a gesture was cancelled and its ordered URL requests.
    /// The caller opens each returned URL once through `Cx::open_url` or `BodyCx::open_url`.
    ///
    /// It also ends the drag session a `CancelReason::Removed` cancel left running on this canvas, with no gesture
    /// running too, while the host still records that session; one it no longer records is left to its release. The
    /// response then reports no cancelled gesture. Only a session the canvas started ends, and no
    /// press with it. When the gesture asked for a session while another source's session was running, that session
    /// and its press run on.
    pub fn cancel(self, ctx: &Context, canvas: Id, selected: &mut dyn CanvasTool, reason: CancelReason) -> ToolHostResponse {
        let ToolHost { momentary, command_stand_in, alt_stand_in, .. } = self;
        // The press is still held: its later moves and release are not the next gesture's.
        let (taken, detached) = with_session(ctx, state_id(canvas), |slot: &mut HostState| {
            let taken = slot.gesture.take().map(|active| (active, slot.rect, slot.space, slot.around.clone()));
            slot.spent |= taken.is_some();
            // A cancelled press of the momentary Hand is no click: its release opens no menu.
            if taken.is_some() {
                slot.secondary = None;
            }
            (taken, std::mem::take(&mut slot.detached_session))
        });
        // The session a `Removed` cancel left running ends with the host's cancel too, also when a press of another
        // button began a gesture meanwhile; a gesture that runs a session itself ends it below.
        let taken_started = taken.as_ref().is_some_and(|(active, ..)| active.started);
        // Only the canvas's own session ends, and no press: the press that began it ended with the `Removed` cancel.
        if !taken_started && let Some(started) = detached {
            drag::end_detached(ctx, canvas, started);
        }
        let Some((active, rect, space, around)) = taken else { return ToolHostResponse::default() };
        // A press that latched a stand-in ran without the momentary set, so the stand-in comes first.
        let stand_in = match active.stand_in {
            Some(StandInKey::Command) => command_stand_in,
            Some(StandInKey::Alt) => alt_stand_in,
            None => None,
        };
        let latched = active.momentary;
        // As at the end of a pass that ends a drag.
        if let Some(momentary) = momentary.as_deref() {
            note_held_key(ctx, canvas, &around, momentary);
        }
        let tool: &mut dyn CanvasTool = match stand_in {
            Some(stand_in) => stand_in,
            None => run_as(momentary, latched, selected),
        };
        // PLAN: `keys::held_keys` answers for the running viewport, not the canvas's last one; shortcuts-w2 owns a viewport form.
        let down = keys::held_keys(ctx);
        let mut cx = ToolContext::new(rect.unwrap_or(Rect::NOTHING), space)
            .pointer(Some(active.last))
            .gesture(Some(active.id))
            .down(&down)
            .caps_lock(lock_keys::caps_lock(ctx))
            .in_pass(ctx);
        tool.cancel(reason, &mut cx);
        // The runtime ends a session only on its button's release, Escape or blur: a cancel made here ends it too. A
        // session another source ran when the tool asked for one is not the gesture's, and runs on.
        if active.started {
            drag::cancel_from(ctx, canvas, reason);
        }
        let urls = apply_cancel_requests(ctx, canvas, cx.take_requests());
        ToolHostResponse { urls, cancelled: true, ..ToolHostResponse::default() }
    }

    /// The app switches tools away from `leaving` on the canvas `canvas`: build the host as for [`ToolHost::cancel`].
    /// A gesture in progress is cancelled as `cancel` does. With none, `leaving` is handed
    /// [`CanvasTool::cancel`] with [`CancelReason::HostChanged`] and the canvas's last-pass context, so a tool with an
    /// open draft ends it as its documentation says (the Pen commits a path with enough anchors). Call it before the
    /// app selects the next tool. Returns whether a tool was told: false only before the canvas's first pass.
    pub fn switch_from(self, ctx: &Context, canvas: Id, leaving: &mut dyn CanvasTool) -> bool {
        // The keys held for the leaving tool while a momentary one ran are not the next tool's.
        with_session(ctx, state_id(canvas), |slot: &mut HostState| slot.kept_claims = ToolClaims::NONE);
        if self.cancel(ctx, canvas, leaving, CancelReason::HostChanged).cancelled {
            return true;
        }
        let Some((rect, space)) = with_session(ctx, state_id(canvas), |slot: &mut HostState| slot.space.map(|space| (slot.rect, space))) else {
            return false;
        };
        let down = keys::held_keys(ctx);
        let mut cx = ToolContext::new(rect.unwrap_or(Rect::NOTHING), Some(space)).down(&down).caps_lock(lock_keys::caps_lock(ctx)).in_pass(ctx);
        leaving.cancel(CancelReason::HostChanged, &mut cx);
        // `switch_from` has no response to carry URLs in; only a cancelled gesture reports them.
        apply_cancel_requests(ctx, canvas, cx.take_requests());
        // The tool's events land with the app in its next pass.
        frame::request_repaint(ctx);
        true
    }

    /// Whether the canvas `canvas` has a gesture in progress: the app finishes a drag with the tool it started
    /// with, whatever tool a key or command selects meanwhile, and starts no momentary tool during one.
    pub fn in_gesture(ctx: &Context, canvas: Id) -> bool {
        with_session(ctx, state_id(canvas), |state: &mut HostState| state.gesture.is_some())
    }

    /// Whether the active tool gesture owns the view's wheel navigation.
    pub(crate) fn freezes_wheel(ctx: &Context, canvas: Id) -> bool {
        with_session(ctx, state_id(canvas), |state: &mut HostState| state.gesture.is_some() && state.claims.freeze_wheel)
    }

    /// Whether the tool claims the wheel turned with Shift, Ctrl or Cmd held on a canvas with a view
    /// ([`ToolClaims::modified_wheel`]).
    pub(crate) fn takes_modified_wheel(ctx: &Context, canvas: Id) -> bool {
        with_session(ctx, state_id(canvas), |state: &mut HostState| state.claims.modified_wheel)
    }

    /// Whether a control the body of the canvas `canvas` shows (a canvas control, a box, a handle set) has a gesture
    /// in progress: a drag of one of them, not the tool's (that is [`in_gesture`](Self::in_gesture)). It reads the
    /// controls' own gesture records in the viewport the canvas last ran in; false before the canvas's first pass.
    pub fn controls_pressing(ctx: &Context, canvas: Id) -> bool {
        let viewport = with_session(ctx, state_id(canvas), |state: &mut HostState| state.viewport);
        crate::primitives::member_gesture_running(ctx, viewport, canvas)
    }

    /// Hands the held primary press to the tool part of the canvas `canvas`, which is the id of the `Canvas` response
    /// (`CanvasOutput::response.id`): the rest of the press runs as the selected tool's press from `origin`. Does
    /// nothing when no press can be handed over (see [`crate::primitives::hand_over_press`]: a control's held primary
    /// press is one). A canvas control that held the press ends its drag where it is, as on the button's release, in
    /// the canvas's next run, and the tool gets the press in the run after.
    pub fn hand_over_press(ctx: &Context, canvas: Id, origin: Pos2) {
        crate::primitives::hand_over_press(ctx, canvas, super::BACKGROUND.into(), origin);
    }

    /// The canvas space the host of `canvas` used in its last pass, `None` before its first.
    pub fn shown_space(ctx: &Context, canvas: Id) -> Option<CanvasSpace> {
        with_session(ctx, state_id(canvas), |state: &mut HostState| state.space)
    }
}

/// The part of the node that describes the tool's drawing, below the canvas's node.
const TOOL_NODE: PartKey = PartKey::new("tool");
/// The parts of the nodes that describe the tool's anchors, repeated by the anchor's place in reading order, below
/// the tool's node.
const TOOL_ANCHOR: PartKey = PartKey::new("tool anchor");

/// Emits what the tool is to assistive technology through the sub-node path of the canvas's component: a hover-only
/// graphics object over the drawing's bounds (no size at the canvas centre without bounds), and a child object of no
/// size at each anchor, clamped to the canvas. The object declares Increment and Decrement while the tool claims the
/// nudges. The ids derive from the canvas id, so they stay the same from pass to pass.
fn report_access(ctx: &Context, canvas: &ToolPass, (rect, clip): (Rect, Rect), tool: &ToolAccess, nudges: bool) {
    let owner = canvas.id;
    let to_screen = |point: kurbo::Point| canvas.space.map(|space| space.view.to_screen(point));
    let bounds = tool.bounds.and_then(|bounds| {
        let corners = [(bounds.x0, bounds.y0), (bounds.x1, bounds.y0), (bounds.x1, bounds.y1), (bounds.x0, bounds.y1)];
        let corners: Option<Vec<Pos2>> = corners.into_iter().map(|(x, y)| to_screen(kurbo::Point::new(x, y))).collect();
        corners.map(|corners| Rect::from_points(&corners).intersect(rect)).filter(|bounds| bounds.is_positive())
    });
    let at_centre = Rect::from_center_size(rect.center(), Vec2::ZERO);
    let tool_part = PartRef::from(TOOL_NODE);
    let mut node = SubNode::new(tool_part, Role::GRAPHICS_OBJECT);
    node.name = Name::Text(tool.name.clone());
    node.description.clone_from(&tool.description);
    if let Some(value) = &tool.value {
        node.value(value.clone());
    }
    if nudges {
        node.steps();
    }
    access::report_sub(ctx, &sub_decl(owner, &node, (bounds.unwrap_or(at_centre), clip), owner));
    let parent = access::sub_node_id(owner, tool_part);
    for (index, anchor) in (0u64..).zip(&tool.anchors) {
        let mut node = SubNode::new(PartRef::from((TOOL_ANCHOR, index)), Role::GRAPHICS_OBJECT);
        node.name = Name::Text(anchor.name.clone());
        node.description.clone_from(&anchor.description);
        let place = to_screen(anchor.at).map_or(at_centre, |at| Rect::from_center_size(rect.clamp(at), Vec2::ZERO));
        access::report_sub(ctx, &sub_decl(owner, &node, (place, clip), parent));
    }
}

/// The arrow nudge of `intents` as a tool key, with the keys held at its press.
fn take_nudge(intents: &mut keys::Intents) -> Option<ToolKey> {
    let held = intents.nudge_held().to_vec();
    intents.take_nudge().map(|(direction, mods)| ToolKey::Nudge { direction, mods, held })
}

/// An AccessKit Increment or Decrement on the tool's node.
fn is_tool_step(request: &AccessRequest) -> bool {
    matches!(request.action, AccessAction::Increment | AccessAction::Decrement) && request.target == Some(TOOL_NODE.into())
}

/// The rows of a tool's readout or hud: each a label and its value.
type ReadoutRows = Vec<(Label, String)>;

/// Paints the box of rows a tool asked for and returns it: its hud, which replaces a readout asked for in the same pass
/// (one box per pass), always paints beside its point and may name its own place, else its readout, which paints while
/// readouts show, at the readout corner of the pointer. A box at the `pointer` needs one; a hud at a named place shows
/// without it.
fn show_readout(ctx: &Context, env: &Env, pointer: Option<Pos2>, hud: Option<HudRequest>, readout: Option<ReadoutRows>) -> Option<ToolReadout> {
    let (at, rows, paints, corner) = match hud {
        Some((rows, Some(at))) => (at, rows, true, ReadoutCorner::Beside),
        Some((rows, None)) => (pointer?, rows, true, ReadoutCorner::Beside),
        None => (pointer?, readout?, readouts_shown(ctx), readout_corner(ctx)),
    };
    if paints {
        crate::contract::ghost::readout_at(ctx, &env.view(), at, &rows, corner);
    }
    Some(ToolReadout { at, rows })
}

/// A sub-node of the canvas that is read only: not focusable, not clickable, never the active part. `clip` is the part
/// of the screen the canvas shows in.
fn sub_decl(owner: Id, node: &SubNode, (rect, clip): (Rect, Rect), parent: Id) -> SubDecl<'_> {
    SubDecl {
        owner,
        component: "",
        node,
        rect,
        clip,
        enabled: true,
        focusable: false,
        clickable: false,
        context_menu: false,
        active: false,
        face: None,
        label: "",
        parent,
    }
}

/// Paints the tool over the canvas, under the clip of the body it runs in: the canvas's view. A shared momentary tool whose
/// drag is another canvas's (`runs_here` is false) paints nothing here.
fn paint_tool(ui: &Ui, env: &Env, tool: &dyn CanvasTool, cx: ToolContext<'_>, runs_here: bool) {
    if !runs_here {
        return;
    }
    let painter = ui.painter().clone();
    let record = RefCell::new(PaintRecord::default());
    let draw = Draw::new(
        &painter,
        &record,
        DrawEnv { tokens: &env.tokens, direction: env.direction, ink: env.ink, mark: env.get::<crate::primitives::FlagMark>() },
    );
    let content = ContentPainterCx::new(painter.clone(), env, env.ink);
    let march = March { policy: env.motion, dash: env.tokens.stroke.dash };
    tool.paint(&draw, &cx.painter(&content, march).styled(host_style(ui, env)));
}

/// The style context the host paints with: the secondary variant of the pass's env.
fn host_style<'a>(ui: &'a Ui, env: &'a Env) -> StyleCx<'a> {
    StyleCx::new(
        ui.ctx(),
        &env.tokens,
        &env.values,
        env.size,
        Variant::SECONDARY,
        env.direction,
        env.scale,
        env.os,
        env.active,
        env.key,
        env.line_ratio,
    )
    .surface_ink(env.ink)
}

/// Paints the smart kinds of the snap `lines` and the `measures` over the canvas through the smart guides' own loops, in
/// `color` or the theme's smart guide colour. `SmartGuides` itself paints only inside a canvas body, which the host is
/// not in.
fn paint_smart_lines(ui: &Ui, env: &Env, space: Option<CanvasSpace>, lines: &[SnapLine], measures: &[Measure], color: Option<DataColor>) {
    let Some(space) = space else { return };
    let smart: Vec<SmartLine> = lines.iter().filter(|line| line.kind.is_smart()).map(|line| SmartLine::of(line, space.view.visible())).collect();
    if smart.is_empty() && measures.is_empty() {
        return;
    }
    let content = ContentPainterCx::new(ui.painter().clone(), env, env.ink);
    let style = style_of(&host_style(ui, env), &SmartGuides::new(&[], &[]));
    paint_lines(&content, &space, &smart, &style, color);
    paint_measures(&content, &space, measures, &style, color, &env.units());
}

/// The hover sample of the pass: the pointer's latest position with the pen's reading.
fn hover_pointer(frame: &PointerFrame, press: PressState) -> Option<ToolPointer> {
    let pos = frame.pos?;
    Some(
        ToolPointer::new(pos, PointerButton::Primary, frame.time)
            .kind(frame.kind)
            .verified_kind(frame.verified_kind)
            .mods(press.mods)
            .sample(press.sample.or(frame.sample).unwrap_or(PointerSample::new(1.0))),
    )
}

/// Every key without Ctrl or Cmd, with and without Shift: the keys a tool that kept the keyboard types with. The
/// app's chords (Cmd+Z, Cmd+S) still run. Enter, Escape, Delete and Backspace are left out: Enter and Escape reach the
/// tool as `Submit` and `Cancel` with their modifiers in `ToolContext::mods`, and the deletes as [`delete_chords`].
fn kept_chords() -> impl Iterator<Item = Chord> {
    Key::ALL
        .iter()
        .filter(|key| !matches!(key, Key::Enter | Key::Escape | Key::Delete | Key::Backspace))
        .flat_map(|key| [Mods::NONE, Mods::SHIFT].map(|mods| Chord::new(mods, *key)))
}

/// The deletes a tool that claims them takes: the plain ones, and with the keyboard kept also with Alt held. They
/// reach it as `ToolKey::Delete`. Alt+Backspace is otherwise the app's (Photoshop's Fill with the foreground colour);
/// a polygonal lasso keeps the keyboard while its outline is open, so Backspace removes its last point while Alt
/// holds the straight-segment switch.
fn delete_chords(claims: ToolClaims) -> impl Iterator<Item = Chord> {
    let mods: &[Mods] = match (claims.deletes, claims.keyboard) {
        (false, _) => &[],
        (true, false) => &[Mods::NONE],
        (true, true) => &[Mods::NONE, Mods::ALT],
    };
    mods.iter().flat_map(|mods| [Key::Delete, Key::Backspace].map(|key| Chord::new(*mods, key)))
}

/// Every chord `claims` holds from the app's shortcuts. Without `keeps_space` a kept keyboard leaves Space, with and
/// without Shift, to the momentary Hand.
fn claimed_chords(claims: ToolClaims, keeps_space: bool) -> impl Iterator<Item = Chord> {
    kept_chords()
        .filter(move |chord| claims.keyboard && (keeps_space || chord.key != Key::Space))
        .chain(delete_chords(claims))
        .chain(claims.keys.iter().copied())
}

/// The chords the keymap binds in the scope that the held momentary Hand makes work (`holds` of
/// [`MomentaryCommands::Hand`]), whichever command binds them there. Empty before the window has a keymap.
fn hand_scope_chords(ctx: &Context) -> Vec<Chord> {
    let hand = MomentaryCommands::Hand.id();
    let Some(scope) = MomentaryCommands::holds().into_iter().find_map(|(id, scope)| (id == hand).then(|| scope.name())) else {
        return Vec::new();
    };
    // Reads the keymap, so a change of it runs the canvas's view again.
    commands::keymap_generation(ctx);
    let Some(keymap) = commands::keymap(ctx) else { return Vec::new() };
    let mut chords = Vec::new();
    for def in keymap.catalog() {
        for binding in keymap.bindings(&def.command) {
            let home = binding.scope.as_ref().unwrap_or(&def.scope);
            if home.as_str() == scope
                && let Some(chord) = binding.trigger.chord()
            {
                chords.push(chord);
            }
        }
    }
    chords
}

/// Holds the keys of `claims`, the running tool's and those of the tool a momentary one stands in for, from the app until
/// the next pass. Between presses a host that runs a momentary set leaves Space to its Hand; `in_gesture` keeps it. The
/// replaced tool's keys leave out `hand_keys`, the chords of the scope the held Hand makes work: they run their commands.
fn hold_keys(ctx: &Context, canvas: Id, claims: [ToolClaims; 2], runs_momentary: bool, in_gesture: bool, hand_keys: &[Chord]) {
    let keeps_space = !runs_momentary || in_gesture;
    let [running, kept] = claims;
    let kept_chords = claimed_chords(kept, keeps_space).filter(|chord| !hand_keys.contains(chord));
    for chord in claimed_chords(running, keeps_space).chain(kept_chords) {
        keys::claim(ctx, canvas, chord);
    }
    if running.alt_tap {
        keys::claim_alt_tap(ctx, canvas);
    }
    if !running.keyboard && in_gesture {
        keys::claim(ctx, canvas, Chord::new(Mods::NONE, Key::Space));
    }
}

/// The sample of a press at `pos` taken at `time`: the button the press runs with, and its sample.
fn press_pointer(start: PressStart, pos: Pos2, time: f64, press: &PressState, kind: PointerKind, verified_kind: Option<PointerKind>) -> ToolPointer {
    ToolPointer::new(pos, start.button, time)
        .kind(kind)
        .verified_kind(verified_kind)
        .mods(press.mods)
        .sample(press.sample.unwrap_or(PointerSample::new(1.0)))
        .clicks(start.clicks)
}

/// One pass of the host: the tool, the state and what the calls produced.
///
/// `'t` is the stand-ins' own lifetime: the host lends them for one run, so `Run`'s borrows need not outlive the host.
struct Run<'a, 't> {
    /// The selected tool.
    selected: &'a mut dyn CanvasTool,
    temporary_tool: bool,
    /// The momentary set: its tool in `momentary` runs in place of the selected one.
    set: Option<&'a mut Momentary>,
    space: Option<CanvasSpace>,
    /// The view on screen changed since the last pass, other than by the tool itself: a held drag updates at the
    /// still pointer.
    view_moved: bool,
    /// A call on the tool itself (not a finished momentary Hand's glide) set a view in this pass.
    tool_moved_view: bool,
    /// A drag call ran in this pass, observing `space` as `glide` left it.
    drag_saw_view: bool,
    view_target: Option<ViewTarget>,
    /// The canvas's navigation choices, for the clamp a tool applies to a view it sets itself.
    navigation: NavigationOptions,
    /// The canvas's id: the source of the drag sessions its tool starts.
    canvas: Id,
    /// The device kind of the pass's pointer.
    kind: PointerKind,
    verified_kind: Option<PointerKind>,
    slop: f32,
    down: &'a keys::HeldKeys,
    caps: bool,
    rect: Rect,
    mods: Mods,
    time: f64,
    ctx: &'a Context,
    env: &'a Env,
    snap: Option<&'a Snap>,
    state: &'a mut HostState,
    response: ToolHostResponse,
    /// The last drag sample's automatic pass-clock request, superseded by a later explicit or hover request.
    drag_past_edge: Option<Vec2>,
    requests: ToolRequests,
    /// A gesture was cancelled in this pass: its Escape is not a key for the tool.
    cancelled: bool,
    /// The gesture whose press, release or cancel is being delivered: the gesture is already out of the state, or not
    /// yet in it.
    ending: Option<GestureId>,
    /// The tool of hover (the lent stand-in, else the tool in effect) autoscrolls on hover, in its state after
    /// `each_pass`.
    hover_scrolls: bool,
    /// The tool had a hover over the canvas this pass: its tip request, or none, replaces the standing tip.
    hovered: bool,
    /// The Command stand-in.
    command: Option<&'a mut (dyn CanvasTool + 't)>,
    /// The Alt stand-in.
    alt: Option<&'a mut (dyn CanvasTool + 't)>,
    /// The stand-in lent to hover, cursor, paint and keys while no gesture runs (its key is held and the selected tool
    /// does not take a primary press, or lends the pointer).
    lent: Option<StandInKey>,
    /// A press may run a stand-in: no momentary tool is in effect.
    stand_ins: bool,
    /// The momentary tool in effect in the pass.
    momentary: Option<MomentaryTool>,
    /// A drag session a tool asked for inside `press`, before its gesture exists: `begin` starts it once the press is
    /// claimed and drops it otherwise.
    pending_drag: Option<DragRequest>,
    /// The gesture whose release or cancel is being delivered started a drag session.
    ended_session: bool,
    /// The release of the gesture is being delivered: its calls run with the pointer's modifiers, not the ones held at the start of the pass.
    release_mods: bool,
    /// The tool had a press or a drag call this pass: what it asked to show beside the pointer replaces the gesture's box.
    answered: bool,
    /// Where the snap lines and measures of the pass's last press or drag call sit in `requests`.
    gesture_lines: Option<GestureLines>,
}

/// Removes `range` from `items`; a range that no longer fits (nothing else removes from them) removes nothing.
fn cut<T>(items: &mut Vec<T>, range: Range<usize>) {
    if range.start <= range.end && range.end <= items.len() {
        items.drain(range);
    }
}

/// The snap lines and measures one press or drag call added, as ranges of the pass's `requests`.
#[derive(Clone, Debug)]
struct GestureLines {
    snapped: Range<usize>,
    measures: Range<usize>,
}

impl<'a, 't: 'a> Run<'a, 't> {
    fn context(&self, pointer: Option<ToolPointer>) -> ToolContext<'a> {
        let cx = ToolContext::new(self.rect, self.space)
            .view_target(self.view_target)
            .navigation(self.navigation)
            .pointer_motion(pointer::with_pass_pointer(self.ctx, |pass| pass.moved))
            .pointer(pointer)
            .mods(pointer.filter(|_| self.release_mods).map_or(self.mods, |pointer| pointer.mods))
            .time(self.time)
            .slop(self.slop)
            .down(self.down)
            .caps_lock(self.caps)
            .gesture(self.state.gesture.map(|active| active.id).or(self.ending))
            .over_target(self.over_target())
            .eases(self.state.eases);
        let cx = cx.env(self.env).in_pass(self.ctx);
        match self.snap {
            Some(snap) => cx.snapping(snap),
            None => cx,
        }
    }

    /// Whether a drag session the running (or just ended) gesture started has a target that would take it now.
    fn over_target(&self) -> bool {
        self.state.gesture.map_or(self.ended_session, |active| active.started) && drag::mark(self.ctx).is_some()
    }

    /// Starts the drag session of `request` under the canvas's id. A running session stays (`drag::start`).
    fn open_session(&self, request: DragRequest) {
        drag::start(self.ctx, self.canvas, &self.env.view(), request.payload, request.also.into_iter().collect(), request.preview);
    }

    /// A tool asked for a drag session: one per gesture. Before the gesture is stored (a request made in `press`) the
    /// request waits for `begin`.
    fn request_session(&mut self, request: DragRequest) {
        let Some(active) = self.state.gesture.as_mut() else {
            self.pending_drag = Some(request);
            return;
        };
        if !std::mem::replace(&mut active.started, true) {
            self.open_session(request);
        }
    }

    /// Whether the tool of the running (or just ended) press is the momentary set's, lent by a modifier of the selected
    /// Hand.
    fn lent_by_hand(&self) -> bool {
        matches!(self.momentary, Some(MomentaryTool::ZoomIn | MomentaryTool::ZoomOut))
            && self.set.as_deref().is_some_and(super::Momentary::zoom_by_hand)
    }

    /// Takes what a call asked for. A view it set is the view the calls after it in the pass start from.
    fn absorb(&mut self, mut cx: ToolContext<'_>, selected: bool) {
        self.state.eases = self.state.eases.max(cx.eases_asked());
        let asked = cx.take_requests();
        let temporary = self.state.gesture.map_or(self.temporary_tool, |active| active.temporary_tool);
        if selected && !temporary {
            self.response.zoom_step = asked.zoom_step.or(self.response.zoom_step);
        }
        // A view set later in the pass without a zoom (a cancel) takes back what an earlier call reported. A pan (a
        // Hand's glide that still runs) moves the zoomed view on.
        if asked.zoom.is_some() || (asked.view.is_some() && asked.pan.is_none()) {
            self.response.zoom = asked.zoom.filter(|_| (selected || self.lent_by_hand()) && !temporary);
        }
        self.requests.readout = asked.readout.or(self.requests.readout.take());
        self.requests.repaint |= asked.repaint;
        self.requests.hud = asked.hud.or(self.requests.hud.take());
        self.requests.tip = asked.tip.or(self.requests.tip.take());
        self.requests.snapped.extend(asked.snapped);
        self.requests.measures.extend(asked.measures);
        self.requests.urls.extend(asked.urls);
        self.requests.announce.extend(asked.announce);
        self.requests.pan = asked.pan.or(self.requests.pan);
        if let Some(request) = asked.drag {
            self.request_session(request);
        }
        if let Some(at) = asked.autoscroll_at {
            self.scroll_past(at);
        }
        if let Some(view) = asked.view {
            // The last view wins, including a local Escape/reset that supersedes a drag earlier in this pass.
            self.requests.rotation = asked.rotation;
            if let Some(space) = self.space.as_mut() {
                space.set_view(view);
            }
            self.response.view = Some(view);
            self.requests.ease = asked.ease;
            self.tool_moved_view = true;
        }
    }

    /// The tool `who` names: a stand-in, or for `None` and for a stand-in that is not set the momentary tool in effect,
    /// else the selected tool.
    fn pick_as(&mut self, who: Option<StandInKey>) -> &mut dyn CanvasTool {
        let stand = match who {
            Some(StandInKey::Command) => self.command.as_deref_mut(),
            Some(StandInKey::Alt) => self.alt.as_deref_mut(),
            None => None,
        };
        match stand {
            Some(stand) => stand,
            None => run_as(self.set.as_deref_mut(), self.momentary, &mut *self.selected),
        }
    }

    /// The pass of the tool of the moment, which advances its drag or glide. The canvases of an app share the momentary
    /// set's tools, and only the canvas a tool was pressed on is its own.
    fn each_pass_own(&mut self, pointer: Option<ToolPointer>) {
        if self.runs_here() {
            self.call(pointer, |tool, cx| tool.each_pass(cx));
        }
    }

    /// Whether the drag or glide of the tool of the moment is this canvas's: only then does it advance and paint here.
    fn runs_here(&self) -> bool {
        let stand_in = self.state.gesture.map_or(self.lent, |active| active.stand_in);
        stand_in.is_some() || self.momentary.is_none_or(|tool| self.owns(tool))
    }

    /// Gives `key` to the tool of the moment; returns whether it acted. The momentary Hand acts on no key, but a key ends its
    /// glide: one pressed over this canvas leaves the glide of another alone.
    fn key(&mut self, key: &ToolKey) -> bool {
        if self.momentary == Some(MomentaryTool::Hand) && !self.runs_here() {
            return false;
        }
        self.call(None, |tool, cx| tool.key(key, cx))
    }

    /// Whether the drag or glide of the set's `tool` is this canvas's.
    fn owns(&self, tool: MomentaryTool) -> bool {
        self.set.as_deref().is_none_or(|set| set.runs_on(tool, self.canvas))
    }

    /// The selected tool's pass while a momentary tool stands in for it.
    fn each_pass_lent(&mut self) {
        if self.momentary.is_some() {
            let mut cx = self.context(None);
            self.selected.each_pass_lent(&mut cx);
            self.absorb(cx, false);
        }
    }

    /// A call on the tool of the moment: the running gesture's, else the lent stand-in, else the selected tool.
    fn call<R>(&mut self, pointer: Option<ToolPointer>, run: impl FnOnce(&mut dyn CanvasTool, &mut ToolContext<'_>) -> R) -> R {
        let who = self.state.gesture.map_or(self.lent, |active| active.stand_in);
        self.call_as(who, pointer, run)
    }

    fn call_as<R>(
        &mut self,
        who: Option<StandInKey>,
        pointer: Option<ToolPointer>,
        run: impl FnOnce(&mut dyn CanvasTool, &mut ToolContext<'_>) -> R,
    ) -> R {
        let mut cx = self.context(pointer);
        let out = run(self.pick_as(who), &mut cx);
        self.absorb(cx, who.is_none() && self.momentary.is_none());
        out
    }

    /// The stand-in whose key `pointer` holds and which takes the press.
    fn stand_for(&self, pointer: &ToolPointer) -> Option<StandInKey> {
        if !self.stand_ins {
            return None;
        }
        [StandInKey::Command, StandInKey::Alt].into_iter().find(|key| {
            let stand = match key {
                StandInKey::Command => self.command.as_deref(),
                StandInKey::Alt => self.alt.as_deref(),
            };
            held_at(*key, pointer.mods) && stand.is_some_and(|tool| tool.takes(pointer.button, pointer.mods))
        })
    }

    /// Reports [`edge_depth`](Self::edge_depth) at `pos` as the pass's edge overshoot.
    fn scroll_past(&mut self, pos: Pos2) {
        if let Some(past) = self.edge_depth(pos) {
            self.response.past_edge = Some(past);
            self.drag_past_edge = None;
        }
    }

    /// The one edge rule, for a drag, a hover of a tool that autoscrolls on hover and a canvas control that asks to
    /// scroll: how far into the band inside the view's edge (`size.hit.edge`, at most a quarter of the view's shorter
    /// side) or past it `pos` is, toward the edge. A canvas that fills the screen leaves no room past its edge. The
    /// view's rect leaves out the rulers; a canvas without a view measures from its own rect, and an empty one (a
    /// window shrunk to nothing) has no edge.
    fn edge_depth(&self, pos: Pos2) -> Option<Vec2> {
        let rect = self.space.map_or(self.rect, |space| space.view.rect);
        if !rect.is_positive() {
            return None;
        }
        let band = self.env.tokens.size.hit.edge.min(rect.width().min(rect.height()) / 4.0);
        let past = pos - rect.shrink(band).clamp(pos);
        (past != Vec2::ZERO).then_some(past)
    }

    /// With no gesture and no momentary tool, a held stand-in key makes the stand-in the tool of hover, cursor, paint
    /// and keys while the selected tool does not take a primary press, or lends the pointer where it is
    /// (`CanvasTool::lends`, asked after `each_pass` brought the tool up to this pass). A lent stand-in is brought up to
    /// the pass too, and its hover policy is the one that scrolls.
    fn lend(&mut self, pointer: Option<ToolPointer>, takes_primary: bool) {
        if self.state.gesture.is_none() && self.momentary.is_none() {
            let lends = !takes_primary || {
                let cx = self.context(pointer);
                self.pick_as(None).lends(&cx)
            };
            self.lent = [StandInKey::Command, StandInKey::Alt].into_iter().find(|key| {
                let set = match key {
                    StandInKey::Command => self.command.is_some(),
                    StandInKey::Alt => self.alt.is_some(),
                };
                lends && set && held_at(*key, self.mods)
            });
        }
        if self.lent.is_some() {
            self.call(pointer, |tool, cx| tool.each_pass(cx));
        }
        self.hover_scrolls = self.pick_as(self.lent).autoscrolls_on_hover();
    }

    /// Advances the glide of a momentary Hand that is not the tool of this pass.
    fn glide(&mut self, pass: &ToolPass) {
        if self.momentary == Some(MomentaryTool::Hand) || !self.owns(MomentaryTool::Hand) {
            return;
        }
        let before = self.space.map(|space| (space.view, space.target()));
        let mut cx = self.context(None);
        let Some(hand) = self.set.as_deref_mut().and_then(Momentary::gliding_hand) else { return };
        hand.each_pass(&mut cx);
        let moved = self.tool_moved_view;
        self.absorb(cx, false);
        self.tool_moved_view = moved;
        if let Some(view) = self.response.view.as_mut() {
            *view = pass.clamped(*view, self.requests.pan.is_some() && before.is_some_and(|(_, target)| target.center != view.center));
            if let Some(space) = self.space.as_mut() {
                space.set_view(*view);
            }
        }
        self.view_moved |= self.space.map(|space| space.view) != before.map(|(view, _)| view);
    }

    fn report(&mut self, phase: GesturePhase) {
        let ends = matches!(phase, GesturePhase::Commit | GesturePhase::Cancel);
        if ends || self.response.gesture.is_none() {
            self.response.gesture = Some(phase);
        }
    }

    /// Offers a press to the tool when it takes the button, else to the stand-in whose key is held; a press the selected
    /// tool answers `Ignored` goes to that stand-in too. A refused, ignored or whole press is spent.
    fn begin(&mut self, pointer: ToolPointer) {
        let mut who = None;
        // A primary press beside a popup that asks its owner about such presses (a colour popover) is that popup's
        // dismissal: the selected tool does not take it, while a momentary tool or a held stand-in (navigation) does.
        let dismissal = self.momentary.is_none() && pointer.button == PointerButton::Primary && overlay::press_beside_asking(self.ctx);
        if dismissal || !self.pick_as(None).takes(pointer.button, pointer.mods) {
            who = self.stand_for(&pointer);
            if who.is_none() {
                self.state.spent = true;
                if pointer.button == PointerButton::Secondary {
                    self.state.secondary = Some(SecondaryPress { mods: pointer.mods, momentary: self.momentary });
                }
                return;
            }
        }
        let id = next_gesture_id(self.ctx);
        self.ending = Some(id);
        self.pending_drag = None;
        self.answered = true;
        if who.is_none()
            && let Some(tool) = self.momentary
            && let Some(set) = self.set.as_deref_mut()
        {
            set.note_press(tool, self.canvas);
        }
        self.mark_gesture_lines();
        let mut action = self.call_as(who, Some(pointer), |tool, cx| tool.press(&pointer, cx));
        self.close_gesture_lines();
        if action == ToolAction::Ignored
            && who.is_none()
            && let Some(key) = self.stand_for(&pointer)
        {
            who = Some(key);
            self.pending_drag = None;
            // What the tool that ignored the press marked goes with it.
            self.mark_gesture_lines();
            action = self.call_as(who, Some(pointer), |tool, cx| tool.press(&pointer, cx));
            self.close_gesture_lines();
        }
        self.ending = None;
        let pending = self.pending_drag.take();
        match action {
            ToolAction::Claimed => {
                let started = pending.is_some();
                if let Some(request) = pending {
                    self.open_session(request);
                }
                self.state.gesture = Some(Active {
                    id,
                    last: pointer,
                    dragged: false,
                    stand_in: who,
                    momentary: self.momentary,
                    mods: pointer.mods,
                    temporary_tool: self.temporary_tool,
                    started,
                });
                if pointer.button == PointerButton::Secondary && who.is_none() && self.pick_as(None).secondary_navigates(pointer.mods) {
                    self.state.secondary = Some(SecondaryPress { mods: pointer.mods, momentary: self.momentary });
                }
                self.report(GesturePhase::Begin);
            }
            ToolAction::Done => {
                self.state.spent = true;
                self.report(GesturePhase::Commit);
            }
            _ => {
                self.state.spent = true;
                self.response.ignored_press = Some(pointer);
                if pointer.button == PointerButton::Secondary {
                    self.state.secondary = Some(SecondaryPress { mods: pointer.mods, momentary: self.momentary });
                }
            }
        }
    }

    /// Hands a plain drag of the selected tool to the stand-in whose key the pass holds (`pointer` carries the pass's
    /// modifiers) and which takes it over
    /// ([`CanvasTool::takes_over`]): the selected tool's gesture ends at `pointer` as its release does, and the
    /// stand-in's begins there with a press of the same button, latched until the button comes up. A stand-in that
    /// does not claim that press leaves the rest of the press spent. The selected tool's release carries `release`: the
    /// button-up's modifiers when the button came up in this pass, else the pass's.
    fn hand_off(&mut self, pointer: ToolPointer, release: Mods) {
        let Some(active) = self.state.gesture else { return };
        if active.stand_in.is_some() || !active.mods.is_none() || !self.stand_ins {
            return;
        }
        let Some(key) = [StandInKey::Command, StandInKey::Alt].into_iter().find(|key| {
            let stand = match key {
                StandInKey::Command => self.command.as_deref(),
                StandInKey::Alt => self.alt.as_deref(),
            };
            held_at(*key, pointer.mods) && stand.is_some_and(|tool| tool.takes_over(pointer.button, pointer.mods))
        }) else {
            return;
        };
        self.end(pointer.mods(release));
        let id = next_gesture_id(self.ctx);
        self.ending = Some(id);
        self.pending_drag = None;
        self.answered = true;
        self.mark_gesture_lines();
        let action = self.call_as(Some(key), Some(pointer), |tool, cx| tool.press(&pointer, cx));
        self.close_gesture_lines();
        self.ending = None;
        let pending = self.pending_drag.take();
        if action == ToolAction::Claimed {
            let started = pending.is_some();
            if let Some(request) = pending {
                self.open_session(request);
            }
            self.state.gesture = Some(Active {
                id,
                last: pointer,
                dragged: false,
                stand_in: Some(key),
                momentary: self.momentary,
                mods: pointer.mods,
                temporary_tool: self.temporary_tool,
                started,
            });
            self.report(GesturePhase::Begin);
        } else {
            self.state.spent = true;
        }
    }

    fn pointer_autoscroll_area(&mut self, who: Option<StandInKey>) -> Option<Rect> {
        let rect = self.space?.view.rect;
        let env = self.env;
        self.pick_as(who).pointer_autoscroll_area(rect, env)
    }

    /// Scroll before delivering a real pointer event so tools sample the same view that the host publishes.
    fn scroll_at_pointer(&mut self, area: Rect, pointer: Pos2) -> bool {
        let Some(space) = self.space.as_mut() else { return false };
        let Some(view) = self.view_target.and_then(|target| Autoscroll::at_pointer(*space, target, &self.navigation, area, pointer)) else {
            return false;
        };
        space.set_view(view);
        self.response.view = Some(view);
        self.requests.ease = None;
        true
    }

    fn drag(&mut self, pointer: ToolPointer, moved: bool) {
        let Some(active) = self.state.gesture.as_mut() else { return };
        active.last = pointer;
        active.dragged = true;
        let who = active.stand_in;
        let event_area = self.pointer_autoscroll_area(who);
        if moved && let Some(area) = event_area {
            self.scroll_at_pointer(area, pointer.pos);
        }
        self.answered = true;
        self.drag_saw_view = true;
        self.mark_gesture_lines();
        self.call(Some(pointer), |tool, cx| tool.drag(&pointer, cx));
        self.close_gesture_lines();
        self.report(GesturePhase::Update);
        self.drag_past_edge = if event_area.is_none() && self.pick_as(who).autoscrolls() { self.edge_depth(pointer.pos) } else { None };
    }

    /// The drag of this pass past the click distance: one call per pointer move of the pass for a tool that takes
    /// every move ([`Self::every_move`]); one call at `pos` for any other tool.
    fn drag_moves(&mut self, start: PressStart, pos: Pos2, press: &PressState) {
        let Some(active) = self.state.gesture else { return };
        // A tool that takes every move gets each move of the pass, a move to the last move's position included. A pass
        // delivers only the moves it was handed: a rerun pass has none. A held pointer resting in the edge band or past
        // it, or over a view that moved under a content tool, keeps one drag per pass. A tool that scrolls on pointer
        // events does not get that edge drag, but a stirred pass without a move (a modifier change) still gives it one
        // drag at the pointer, which does not scroll.
        if self.every_move(start, press) {
            return;
        }
        let event_scroll = self.pointer_autoscroll_area(active.stand_in).is_some();
        let stirred = pointer::with_pass_pointer(self.ctx, |pass| pass.stirred);
        let view_moved = self.view_moved && !self.pick_as(active.stand_in).view_only();
        if stirred || view_moved || (!event_scroll && self.edge_depth(pos).is_some()) {
            self.drag(press_pointer(start, pos, self.time, press, self.kind, self.verified_kind), false);
        }
    }

    /// For a gesture whose tool takes every move: one drag call per pointer move of the pass after its press and before
    /// its release, inside the click distance too, their times spread from the last delivered move to the pass time. False when the tool
    /// does not take every move or the pass has no move to give it.
    fn every_move(&mut self, start: PressStart, press: &PressState) -> bool {
        let Some(active) = self.state.gesture else { return false };
        let event_scroll = self.pointer_autoscroll_area(active.stand_in).is_some();
        if !event_scroll && !self.pick_as(active.stand_in).takes_every_move() {
            return false;
        }
        let moves: Vec<(Pos2, Option<PointerSample>)> = pointer::with_pass_pointer(self.ctx, |pass| {
            let from = pass.events.iter().rposition(|event| matches!(event, PointerEvent::Pressed { .. })).map_or(0, |at| at + 1);
            // A move after the gesture's release is a hover (a pen lifting in the pass), not part of the drag.
            pass.events[from..]
                .iter()
                .take_while(|event| !matches!(event, PointerEvent::Released { button, .. } if *button == start.button))
                .filter_map(|event| match event {
                    PointerEvent::Moved { at, sample, .. } => Some((*at, *sample)),
                    _ => None,
                })
                .collect()
        });
        let (from, count) = (active.last.time, moves.len());
        for (k, (at, sample)) in moves.into_iter().enumerate() {
            let time = if k + 1 == count { self.time } else { from + (self.time - from) * (k + 1) as f64 / count as f64 };
            self.drag(
                press_pointer(start, at, time, press, self.kind, self.verified_kind)
                    .sample(sample.or(press.sample).unwrap_or(PointerSample::new(1.0))),
                true,
            );
        }
        count > 0
    }

    /// A hover with the pointer outside the canvas, for a tool that autoscrolls on hover: the tool follows the pointer
    /// and the view scrolls at the distance past the edge. Nothing runs with a button down, a momentary tool or stand-in
    /// in effect, an open modal (one contained in a region included) or popup layer, another canvas's background under the pointer or the window unfocused.
    fn hover_outside(&mut self, canvas: Id, press: &PressState, frame: &PointerFrame) {
        let Some(pos) = frame.pos else { return };
        if !self.hover_scrolls
            || self.state.gesture.is_some()
            || self.lent.is_some()
            || self.momentary.is_some()
            || press.phase.is_press()
            || pointer::shapes_at(self.ctx, pos)
                .iter()
                .any(|(owner, part)| *owner != canvas && part.is_some_and(|part| part.key == super::BACKGROUND))
            || !self.rect.is_positive()
            || self.rect.contains(pos)
            || !frame.buttons.is_empty()
            || !self.ctx.input(|input| input.focused)
            // A popup or a modal, by rank: a floating bar or panel takes keys only for its focus scope, and the pointer
            // outside the canvas still scrolls the view with one open. A modal contained in a region (an embedded
            // shell's) counts too: it blocks only inside its region, but the view behind it must not scroll.
            || !overlay::open_popups(self.ctx).is_empty()
            || overlay::any_open(self.ctx, OpenFilter::AnyModal)
        {
            return;
        }
        let pointer = ToolPointer::new(pos, PointerButton::Primary, frame.time)
            .kind(frame.kind)
            .verified_kind(frame.verified_kind)
            .mods(frame.mods)
            .sample(frame.sample.unwrap_or(PointerSample::new(1.0)));
        self.call(Some(pointer), |tool, cx| tool.hover(&pointer, cx));
        self.scroll_past(pos);
    }

    /// The Menu key or Shift+F10 reached the focused canvas: the app opens its menu at the view's centre.
    fn menu_key(&mut self) {
        let Some(space) = self.space else { return };
        if space.background().context_key && self.response.context.is_none() {
            self.response.context =
                Some(ContextRequest { at: space.view.rect.center(), mods: self.mods, momentary: self.momentary, source: ContextSource::Key });
        }
    }

    /// Before a press or drag call: the lines and measures an earlier press or drag call of the pass marked for an
    /// earlier pointer sample go, so only the latest sample's show (a tool that takes every move gets several drag calls
    /// in one pass). What other calls marked, `each_pass` among them, stays.
    fn mark_gesture_lines(&mut self) {
        if let Some(GestureLines { snapped, measures }) = self.gesture_lines.take() {
            cut(&mut self.requests.snapped, snapped);
            cut(&mut self.requests.measures, measures);
        }
        let (snapped, measures) = (self.requests.snapped.len(), self.requests.measures.len());
        self.gesture_lines = Some(GestureLines { snapped: snapped..snapped, measures: measures..measures });
    }

    /// After a press or drag call: its lines and measures end here, so what a later call of the pass marks (a key) is
    /// shown in this pass only.
    fn close_gesture_lines(&mut self) {
        if let Some(lines) = self.gesture_lines.as_mut() {
            lines.snapped.end = self.requests.snapped.len();
            lines.measures.end = self.requests.measures.len();
        }
    }

    fn end(&mut self, pointer: ToolPointer) {
        if let Some(active) = self.state.gesture.take() {
            self.ending = Some(active.id);
            self.ended_session = active.started;
            // A release keeps the semantic origin of its press, even after the app restores its selection.
            let temporary = self.temporary_tool;
            self.temporary_tool = active.temporary_tool;
            self.call_as(active.stand_in, Some(pointer), |tool, cx| tool.release(&pointer, cx));
            self.temporary_tool = temporary;
            self.ending = None;
            self.ended_session = false;
            // The readout a drag asked for in this pass goes with the gesture it measured.
            self.requests.readout = None;
            self.report(GesturePhase::Commit);
        }
    }

    fn cancel(&mut self, reason: CancelReason) {
        // Any other cancel (a disabled host) ends the session an earlier `Removed` cancel left running, also when a
        // press of another button began a gesture meanwhile, so its release over a drop target delivers nothing. A
        // session started since then is not that one, and the gesture that started it ends it below. Only the canvas's
        // own session ends, and no press: the press that began it ended with the `Removed` cancel.
        if reason != CancelReason::Removed
            && let Some(started) = self.state.detached_session.take()
        {
            drag::end_detached(self.ctx, self.canvas, started);
        }
        if let Some(active) = self.state.gesture.take() {
            self.ending = Some(active.id);
            self.ended_session = active.started;
            self.call_as(active.stand_in, Some(active.last), |tool, cx| tool.cancel(reason, cx));
            self.ending = None;
            self.ended_session = false;
            // The runtime ends a session only on its button's release, Escape or blur; a cancel made here ends it too.
            // It returns at once when the runtime ended the session already. A canvas shown again after a pass away
            // (`Removed`) leaves the session running: the button still holds it, and its release drops it.
            // A session another source ran when the tool asked for one is not the gesture's, and runs on.
            if active.started && reason != CancelReason::Removed {
                drag::cancel_from(self.ctx, self.canvas, reason);
            }
            // [`ToolHost::cancel`] ends that session if it comes before the release.
            // A gesture without a session of its own keeps the record of one an earlier cancel left running.
            if active.started && reason == CancelReason::Removed {
                self.state.detached_session = Some(drag::started(self.ctx));
            }
            self.requests.readout = None;
            self.report(GesturePhase::Cancel);
            self.cancelled = true;
            self.response.cancelled = true;
        }
    }

    fn hover(&mut self, pointer: ToolPointer) {
        self.call(Some(pointer), |tool, cx| tool.hover(&pointer, cx));
        self.hovered = true;
        if self.hover_scrolls {
            self.scroll_past(pointer.pos);
        }
    }

    /// The edge depth of a hover at `pos`, for a tool that autoscrolls on hover.
    fn hover_edge(&self, pos: Pos2) -> Option<Vec2> {
        self.edge_depth(pos).filter(|_| self.hover_scrolls)
    }

    /// Keeps the modifiers of the pass's secondary press for the menu its release asks for, also in a pass the host
    /// is disabled in.
    fn keep_secondary_mods(&mut self, frame: &PointerFrame) {
        if frame.press.is_some_and(|press| press.button == PointerButton::Secondary) {
            self.state.secondary_mods = frame.press_mods;
        }
    }

    /// The canvas background's press phase of this pass. A pass carries one phase, so a press that moved or
    /// released in the pass it began in starts here.
    fn phase(&mut self, press: &PressState, frame: &PointerFrame) {
        // A right-click during the gesture asks for the menu where it came up; the gesture goes on. Its release comes a
        // pass after its press at the earliest, and can share a pass with the next secondary press, so the request reads
        // the kept modifiers before that press replaces them.
        if let Some(at) = press.context {
            let mods = self.state.secondary_mods.unwrap_or(frame.mods);
            self.response.context = Some(ContextRequest { at, mods, momentary: self.momentary, source: ContextSource::Pointer });
        }
        self.keep_secondary_mods(frame);
        if press.phase.is_press() {
            self.state.rehover = true;
        }
        // Free buttons mean the session a `Removed` cancel left running ended: its button came up. A press of another
        // button while that one is held keeps the record, so the host's cancel still ends the session.
        if frame.buttons.is_empty() {
            self.state.detached_session = None;
        }
        match press.phase {
            PressPhase::Idle => self.state.spent = false,
            PressPhase::Hover => {
                self.state.spent = false;
                // A pointer that stands still keeps the position its last move gave the tool. One that rests in
                // the edge band gets a hover at its own position in every pass, since the view scrolls under it. The
                // first resting pass after a press hovers too: the press dropped the tip, and a pointer that came up
                // where it went down gets it back (WordCraft showed a link's tip again after a Ctrl+click on it).
                // A resting pass that hovers for a stir is that first hover too, so none is left owed to a later pass.
                if let Some(pointer) = hover_pointer(frame, *press) {
                    let rehover = std::mem::take(&mut self.state.rehover);
                    if pointer::with_pass_pointer(self.ctx, |pass| pass.stirred) || rehover || self.hover_edge(pointer.pos).is_some() {
                        self.hover(pointer);
                    }
                }
            }
            PressPhase::Down { start, .. } => {
                self.state.spent = false;
                self.begin(press_pointer(start, start.origin, start.time, press, self.kind, self.verified_kind));
                self.every_move(start, press);
            }
            PressPhase::Held { start, .. } => {
                self.every_move(start, press);
            }
            PressPhase::DragStart { start, pos, .. } | PressPhase::Drag { start, pos, .. } => {
                if self.state.gesture.is_none() && !self.state.spent {
                    self.begin(press_pointer(start, start.origin, start.time, press, self.kind, self.verified_kind));
                }
                // The button came up in the pass that starts the drag: the release follows a pass later, and the moves of
                // this pass already carry the button-up's modifiers.
                // `release` names only the pass's last button-up, so a button no longer held counts too.
                self.release_mods = frame.release == Some(start.button) || !frame.buttons.contains(craft_behavior::Buttons::of(start.button));
                let release = if self.release_mods { press.mods } else { self.mods };
                self.hand_off(press_pointer(start, pos, self.time, press, self.kind, self.verified_kind).mods(self.mods), release);
                self.drag_moves(start, pos, press);
                self.release_mods = false;
            }
            PressPhase::Release { start, pos, click, .. } => {
                if self.state.gesture.is_none() && !self.state.spent {
                    self.begin(press_pointer(start, start.origin, start.time, press, self.kind, self.verified_kind));
                }
                // The moves of this pass already carry the button-up's modifiers, so their drag calls run with them too.
                self.release_mods = true;
                self.every_move(start, press);
                let pointer = press_pointer(start, pos, self.time, press, self.kind, self.verified_kind);
                if let Some(active) = self.state.gesture {
                    // A press that moved past slop and came up within one pass is still a drag.
                    let final_drag = !click && !active.dragged;
                    if let Some(area) = self.pointer_autoscroll_area(active.stand_in) {
                        let scrolled = (active.dragged || final_drag) && self.scroll_at_pointer(area, pointer.pos);
                        if scrolled || final_drag {
                            // Deliver the final sample through the normal drag path, before taking the gesture.
                            let temporary = self.temporary_tool;
                            self.temporary_tool = active.temporary_tool;
                            self.drag(pointer, false);
                            self.temporary_tool = temporary;
                        }
                    } else if final_drag {
                        self.drag(pointer, false);
                    }
                }
                self.end(pointer);
                self.release_mods = false;
                self.state.spent = false;
                // A secondary press the tool refused, or took to move the view (`CanvasTool::secondary_navigates`, the
                // momentary Hand), asks for the menu when it comes up as a click: a right drag pans, orbits or does
                // nothing, and opens no menu where it ends.
                if let (Some(asked), Some(at)) = (self.state.secondary.take(), context_click(press))
                    && press.phase.is_click()
                {
                    self.response.context = Some(ContextRequest { at, mods: asked.mods, momentary: asked.momentary, source: ContextSource::Pointer });
                }
            }
            PressPhase::Cancel { reason, .. } => {
                self.cancel(reason.into());
                self.state.spent = false;
                self.state.secondary = None;
            }
            _ => {}
        }
    }

    /// Offers one key to the tool; the intent is taken from the canvas only when the tool takes the key.
    fn offer(&mut self, intents: &mut keys::Intents, read: impl FnOnce(&mut keys::Intents) -> Option<ToolKey>) -> bool {
        let mut next = intents.clone();
        let Some(key) = read(&mut next) else { return false };
        if !self.key(&key) {
            return false;
        }
        *intents = next;
        self.response.took_key = Some(key);
        true
    }

    /// The keys the canvas holds: intents routed to it while it has focus, the arrows, Enter and Escape while nothing
    /// in the window has focus and no modal layer covers the canvas, and the chords the tool claimed at the end of the
    /// last pass. A session control in the canvas body (`KeyUse::session`) has taken the arrows, Enter and Escape it acts
    /// on before this runs. The Escape of the focused canvas reaches the tool once, through the window's intents
    /// (`with_canvas_window_intents` offers the focused document canvas's Escape); one the tool leaves stays the
    /// canvas's, for the scopes around it.
    fn keys(&mut self, ctx: &Context, canvas: Id, rtl: bool) {
        keys::with_canvas_window_intents(ctx, rtl, |window| {
            let mut taken = self.offer(window, take_nudge);
            taken |= self.offer(window, |intents| intents.take(Intent::Submit).then_some(ToolKey::Submit));
            if !self.cancelled {
                taken |= self.offer(window, |intents| intents.take(Intent::Cancel).then_some(ToolKey::Cancel));
            }
            taken
        });
        let mut intents = keys::intents_of(ctx, Some(canvas), rtl);
        let mut taken = self.offer(&mut intents, take_nudge);
        if self.state.claims.nudges {
            // Increment is the arrow toward the reading end, as for any focused control.
            let forward = if rtl { -Vec2::X } else { Vec2::X };
            taken |= self.offer(&mut intents, |intents| {
                intents.take_access_where(is_tool_step).map(|request| {
                    let direction = if request.action == AccessAction::Increment { forward } else { -forward };
                    ToolKey::nudge(direction, Mods::NONE)
                })
            });
        }
        taken |= self.offer(&mut intents, |intents| intents.take(Intent::Submit).then_some(ToolKey::Submit));
        if taken {
            keys::settle(ctx, Some(canvas), &intents);
        }
        // The keys held for the tool a momentary one stands in for, and the claims of the pass before it started, are not
        // the momentary tool's: it gets none, and the Hand's glide does not stop for them.
        let own = self.momentary.is_none() || self.state.claims_from_momentary;
        if own {
            self.claimed_keys(ctx, canvas, self.state.claims);
        }
        if self.momentary.is_none() {
            self.claimed_keys(ctx, canvas, self.state.kept_claims);
        }
        if own && self.state.claims.alt_tap && keys::take_alt_tap(ctx, canvas) {
            let tap = ToolKey::AltTap;
            if self.key(&tap) {
                self.response.took_key = Some(tap);
            }
        }
    }

    /// Hands the tool of the pass the chords of `claims`, held since the last pass, that were pressed.
    fn claimed_keys(&mut self, ctx: &Context, canvas: Id, claims: ToolClaims) {
        for chord in delete_chords(claims).filter(|chord| keys::take_claimed(ctx, canvas, *chord)) {
            let delete = ToolKey::delete(chord.key == Key::Delete);
            if self.key(&delete) {
                self.response.took_key = Some(delete);
            }
        }
        if claims.keyboard {
            for chord in kept_chords().filter(|chord| keys::take_claimed(ctx, canvas, *chord)) {
                let kept = ToolKey::Kept(chord);
                if self.key(&kept) {
                    self.response.took_key = Some(kept);
                }
            }
        }
        for chord in claims.keys.iter().copied().filter(|chord| keys::take_claimed(ctx, canvas, *chord)) {
            let kept = ToolKey::Kept(chord);
            if self.key(&kept) {
                self.response.took_key = Some(kept);
            }
        }
    }
}
