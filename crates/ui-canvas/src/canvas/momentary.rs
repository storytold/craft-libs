//! Momentary tools, as in Photoshop: tools in effect only while a key is held.
//!
//! Space is the Hand while held, Cmd+Space (Ctrl+Space off the Mac) Zoom In, Alt+Space Zoom Out; Alt added to a held
//! Zoom In zooms out, and a Zoom whose modifier goes up while Space stays down is the Hand again. Rotate View is a
//! command of its own, and with [`MomentaryShift::RotateView`] Shift added to the held Hand is Rotate View. The keys
//! are the [`MomentaryCommands`] set (`Kind::Momentary`): the board fires a press when the key goes down and a release
//! when it comes up. The set is scoped to the canvas (`canvasView`), so the commands go to the canvas that holds the
//! key focus or surrounds it, else the one that held it last.
//! [`ToolHost::run`](super::ToolHost::run) takes them for its canvas and folds them into [`Momentary`], which picks
//! the tool for the pass; [`ToolHost::momentary`](super::ToolHost::momentary) runs that tool instead of the selected
//! one. An app plumbs nothing. A drag that began with a tool finishes with it. Space during a marquee or shape drag is the
//! tool's own key ([`ToolContext::held`](super::ToolContext::held)), and the host withholds it from the shortcuts then.

use super::CanvasTool;
use super::navigate::NavigationOptions;
use super::rotate::RotateViewOverlay;
use super::tools::{HandTool, RotateViewTool, ZoomTool};
use crate::runtime::commands::{CommandChain, FirePhase, HeldDown};
use craft_keymap::Mods;
use egui::{Id, ViewportId};

/// The commands that put a tool in effect while their key is held. They are scoped like [`ViewCommands`](super::ViewCommands): a canvas is
/// an instance of the one `canvasView` scope, and a full-window dialog's canvas leaves it to the dialog. They fire
/// inside a dialog, so Space pans a full-window dialog's canvas.
#[derive(Clone, Copy, Debug, PartialEq, Eq, craft_ui_macros::CommandSet)]
#[command(prefix = "canvasMomentary", scope = "canvasView")]
#[non_exhaustive]
pub enum MomentaryCommands {
    /// The Hand tool while the key is held. While it is held, the keys of the `canvasHand` scope come before every
    /// other scope's: an app binds there what a key does with the Hand held (Photoshop's Space+F).
    #[command(label = "Hand (Hold)", kind = "momentary", modal = "in_dialogs", default = "Space", holds = "canvasHand")]
    Hand,
    /// The Zoom tool, zooming in, while the keys are held.
    #[command(label = "Zoom In (Hold)", kind = "momentary", modal = "in_dialogs", default = "Cmd+Space")]
    ZoomIn,
    /// The Zoom tool, zooming out, while the keys are held.
    #[command(label = "Zoom Out (Hold)", kind = "momentary", modal = "in_dialogs", default = "Alt+Space")]
    ZoomOut,
    /// The Rotate View tool while the key is held.
    #[command(label = "Rotate View (Hold)", kind = "momentary", modal = "in_dialogs")]
    RotateView,
}

impl MomentaryCommands {
    /// Every momentary command.
    pub(super) const ALL: [MomentaryCommands; 4] =
        [MomentaryCommands::Hand, MomentaryCommands::ZoomIn, MomentaryCommands::ZoomOut, MomentaryCommands::RotateView];
}

/// Where the keys of [`MomentaryCommands`] (Space for the Hand, Cmd/Ctrl+Space Zoom In, Alt+Space Zoom Out, Rotate
/// View) go at a canvas that runs no momentary set (either its [`ToolHost`](super::ToolHost) has no
/// [`ToolHost::momentary`](super::ToolHost::momentary) or it runs no tool host).
///
/// An app can set this app-wide at its root (`RootEnv::values`), for a subtree through `with_env`, or for a single
/// canvas with [`Canvas::momentary_keys`](super::Canvas::momentary_keys).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, crate::runtime::env::EnvValue, crate::contract::MemoProps)]
#[non_exhaustive]
pub enum MomentaryKeys {
    /// The canvas takes them and drops them: a canvas without the momentary tools still holds their keys.
    ///
    /// This stays the default so Space over or in a canvas without momentary tools never unexpectedly activates a
    /// focused control or triggers an unrelated binding unless the app opts into [`PassedOn`](Self::PassedOn).
    #[default]
    Taken,
    /// The canvas (or its [`ToolHost`](super::ToolHost)) publishes the momentary commands disabled when no momentary
    /// set runs, so their keys reach the next binding (e.g. a monitor's Play or a slide show's Next).
    PassedOn,
}

/// What a held Shift does to the momentary Hand.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum MomentaryShift {
    /// Shift changes nothing: the Hand stays the Hand.
    #[default]
    Hand,
    /// Hand held with Shift (and no Cmd, Ctrl or Alt) is the Rotate View tool.
    RotateView,
}

/// A tool in effect only while its keys are held.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum MomentaryTool {
    /// The Hand tool.
    Hand,
    /// The Zoom tool, zooming in.
    ZoomIn,
    /// The Zoom tool, zooming out.
    ZoomOut,
    /// The Rotate View tool.
    RotateView,
}

impl MomentaryTool {
    /// Whether the Zoom tool zooms out.
    pub const fn zooms_out(self) -> bool {
        matches!(self, MomentaryTool::ZoomOut)
    }
}

impl From<MomentaryCommands> for MomentaryTool {
    fn from(command: MomentaryCommands) -> Self {
        match command {
            MomentaryCommands::Hand => MomentaryTool::Hand,
            MomentaryCommands::ZoomIn => MomentaryTool::ZoomIn,
            MomentaryCommands::ZoomOut => MomentaryTool::ZoomOut,
            MomentaryCommands::RotateView => MomentaryTool::RotateView,
        }
    }
}

/// Where a key hold began: the window its key went down in, and the canvas that took the press, with the command chain
/// around it. The canvas can be in another window than the key: a window with nothing focused sends its keys to the
/// canvas that held them last.
#[derive(Clone, Debug)]
pub(crate) struct HoldPlace {
    pub(crate) viewport: ViewportId,
    pub(crate) canvas: Id,
    pub(crate) around: CommandChain,
}

/// The momentary tools and the one in effect, kept by the app across passes. The app hands it to
/// [`ToolHost::momentary`](super::ToolHost::momentary), which feeds it the fired [`MomentaryCommands`]s and runs its
/// Hand or Zoom tool in place of the selected tool while a key is held.
#[derive(Clone, Debug)]
pub struct Momentary {
    /// The command whose key is down.
    held: Option<MomentaryCommands>,
    /// Whether a key started the current hold.
    held_from_key: bool,
    /// The press that started the current hold, once the board has named it.
    held_start: Option<HeldDown>,
    /// Where the current key hold began. A set shared by canvases in several windows follows the keys of that window
    /// only: the other windows never see them.
    held_place: Option<HoldPlace>,
    /// The canvas of the last press each of the set's tools took (the Hand, the Zoom, the Rotate View): the only one its
    /// drag or glide moves. A Zoom on one canvas leaves the Hand's glide on another alone.
    pressed_on: [Option<Id>; 3],
    /// Whether the last pass without a gesture took its tool from a modifier of the selected Hand, not from a held key.
    picked_by_hand: bool,
    /// [`picked_by_hand`](Self::picked_by_hand) at the last press the set's Zoom took. A press of the Hand on another
    /// canvas leaves it to the Zoom's drag.
    zoom_by_hand: bool,
    /// The modifiers that last changed what the held key runs, with the momentary command it runs since.
    rebound: Option<(Mods, Option<MomentaryCommands>)>,
    /// The tool the last pass without a gesture chose: the one a drag keeps.
    latched: Option<MomentaryTool>,
    hand: HandTool,
    zoom: ZoomTool,
    rotate: RotateViewTool,
    /// What a held Shift does to the Hand.
    shift: MomentaryShift,
    /// The selected tool is the Hand: Cmd and Alt at a press then give Zoom In and Zoom Out.
    hand_selected: bool,
}

impl Momentary {
    /// The momentary tools under `options`. The Zoom tool reads the document's size from the canvas's space.
    pub fn new(options: NavigationOptions) -> Self {
        Momentary {
            held: None,
            held_from_key: false,
            held_start: None,
            held_place: None,
            pressed_on: [None; 3],
            picked_by_hand: false,
            zoom_by_hand: false,
            rebound: None,
            latched: None,
            hand: HandTool::new(options).lent(),
            zoom: ZoomTool::new(options).lent(),
            rotate: RotateViewTool::default(),
            shift: MomentaryShift::Hand,
            hand_selected: false,
        }
    }

    /// What a held Shift does to the momentary Hand: with [`MomentaryShift::RotateView`], Hand and Shift give the Rotate
    /// View tool.
    #[must_use]
    pub fn shift(mut self, shift: MomentaryShift) -> Self {
        self.shift = shift;
        self
    }

    /// What the momentary Rotate View tool paints over the canvas during a drag. Defaults to
    /// [`RotateViewOverlay::Compass`].
    #[must_use]
    pub fn rotate_overlay(mut self, overlay: RotateViewOverlay) -> Self {
        self.rotate.set_overlay(overlay);
        self
    }

    /// Follows a change of what the momentary Rotate View tool paints over the canvas during a drag. An active drag
    /// keeps the overlay it started with; the new overlay takes effect on the next drag.
    pub fn set_rotate_overlay(&mut self, overlay: RotateViewOverlay) {
        self.rotate.set_overlay(overlay);
    }

    /// Tells the set whether the selected tool is the Hand: with the Hand selected and no Space held, Cmd and Alt at a
    /// press give Zoom In and Zoom Out with the same latch.
    pub fn hand_selected(&mut self, selected: bool) {
        self.hand_selected = selected;
    }

    /// The command whose key is down, if any: the signal an app reads to know the Hand key is held.
    pub fn held(&self) -> Option<MomentaryCommands> {
        self.held
    }

    /// Follows a change of the navigation options.
    pub fn set_options(&mut self, options: NavigationOptions) {
        self.hand.options = options;
        self.zoom.options = options;
    }

    /// Ends a glide of the momentary Hand: the app's clamp of the view moved it, so the view hit a scroll limit.
    pub fn stop_glide(&mut self) {
        self.hand.stop_glide();
    }

    /// Takes a fired momentary command: a press puts its tool in effect, a release ends it. The release of a command that
    /// a later press of another one replaced changes nothing.
    pub fn fired(&mut self, command: MomentaryCommands, phase: FirePhase) {
        if phase == FirePhase::Release && self.held != Some(command) {
            return;
        }
        self.held_from_key = false;
        if phase != FirePhase::Repeat || self.held != Some(command) {
            self.held_start = None;
            self.held_place = None;
            self.rebound = None;
        }
        match phase {
            FirePhase::Press | FirePhase::Repeat => self.held = Some(command),
            FirePhase::Release => self.held = None,
        }
    }

    /// [`fired`](Self::fired), noting whether a key fired it (`from_key`): only a key's hold ends once its key is no
    /// longer down.
    pub(crate) fn fired_by(&mut self, command: MomentaryCommands, phase: FirePhase, from_key: bool) {
        // A hold the app started over a key that is down, also of that key's command, outlasts the key's repeats and release.
        if phase != FirePhase::Press && from_key && self.held.is_some() && !self.held_from_key {
            return;
        }
        self.fired(command, phase);
        if phase != FirePhase::Release {
            self.held_from_key = from_key;
        }
    }

    /// Returns the held command if a key started it.
    pub(crate) fn key_held(&self) -> Option<MomentaryCommands> {
        self.held.filter(|_| self.held_from_key)
    }

    /// Notes `start` as the press that started the current key hold, unless it is already noted. Another press takes over,
    /// also one of the same key, in this window or another one, which counts its own presses: the press noted before is over.
    pub(crate) fn note_start(&mut self, start: HeldDown) {
        let is_start = |noted: &HeldDown| (noted.viewport, noted.key, noted.press) == (start.viewport, start.key, start.press);
        if self.key_held().is_some() && !self.held_start.as_ref().is_some_and(is_start) {
            if let Some(place) = &mut self.held_place {
                place.viewport = start.viewport;
            }
            self.held_start = Some(start);
            self.rebound = None;
        }
    }

    /// Notes the canvas that took a key's press or repeat as the `place` of the current key hold, unless one is noted.
    pub(crate) fn note_place(&mut self, place: impl FnOnce() -> HoldPlace) {
        if self.key_held().is_some() && self.held_place.is_none() {
            self.held_place = Some(place());
        }
    }

    /// Notes that `tool` takes a press on `canvas`.
    pub(crate) fn note_press(&mut self, tool: MomentaryTool, canvas: Id) {
        let [hand, zoom, rotate] = &mut self.pressed_on;
        let pressed = match tool {
            MomentaryTool::Hand => hand,
            MomentaryTool::ZoomIn | MomentaryTool::ZoomOut => {
                self.zoom_by_hand = self.picked_by_hand;
                zoom
            }
            MomentaryTool::RotateView => rotate,
        };
        *pressed = Some(canvas);
    }

    /// Whether a modifier of the selected Hand lent the Zoom its last press.
    pub(crate) fn zoom_by_hand(&self) -> bool {
        self.zoom_by_hand
    }

    /// Whether `tool` runs its drag or glide on `canvas`: false once another canvas had its last press.
    pub(crate) fn runs_on(&self, tool: MomentaryTool, canvas: Id) -> bool {
        let [hand, zoom, rotate] = self.pressed_on;
        let pressed = match tool {
            MomentaryTool::Hand => hand,
            MomentaryTool::ZoomIn | MomentaryTool::ZoomOut => zoom,
            MomentaryTool::RotateView => rotate,
        };
        pressed.is_none_or(|pressed| pressed == canvas)
    }

    /// Where the current key hold began, for a canvas in `viewport` when its key went down in another window.
    pub(crate) fn held_elsewhere(&self, viewport: ViewportId) -> Option<&HoldPlace> {
        self.held_place.as_ref().filter(|place| self.key_held().is_some() && place.viewport != viewport)
    }

    /// The press that started the current key hold, if the board named it.
    pub(crate) fn held_start(&self) -> Option<&HeldDown> {
        self.held_start.as_ref().filter(|_| self.key_held().is_some())
    }

    /// The modifiers that last changed what the held key runs, with the momentary command it runs since. `None` while
    /// the key runs the command its press fired.
    pub(crate) fn rebound(&self) -> Option<(Mods, Option<MomentaryCommands>)> {
        self.rebound
    }

    /// Sets [`rebound`](Self::rebound).
    pub(crate) fn set_rebound(&mut self, rebound: Option<(Mods, Option<MomentaryCommands>)>) {
        self.rebound = rebound;
    }

    /// The tool for this pass with `mods` held. Modifiers pressed after the key still count, in any order: Cmd turns
    /// the Hand into Zoom In, and Alt turns either into Zoom Out. While `in_gesture` (a drag runs), the tool of the
    /// pass before keeps the drag, whatever the keys do.
    pub fn tool(&mut self, mods: Mods, in_gesture: bool) -> Option<MomentaryTool> {
        self.tool_holding(None, false, mods, in_gesture)
    }

    /// [`tool`](Self::tool) with `rebound`, the command that the held keys run through the keymap with this pass's
    /// modifiers: the keys injected input holds with no key event ([`ToolInput::hold`](super::ToolInput::hold)), else
    /// the window key that started the hold, read again once a modifier of its chord goes up or a bound one is added.
    /// `None` keeps the command the key fired; `Some(None)` clears it while the key stays down. With
    /// `navigates` ([`ToolHost::navigates`](super::ToolHost::navigates)) the Hand is in effect whatever the keys hold.
    pub(crate) fn tool_holding(
        &mut self,
        rebound: Option<Option<MomentaryCommands>>,
        navigates: bool,
        mods: Mods,
        in_gesture: bool,
    ) -> Option<MomentaryTool> {
        if in_gesture {
            return self.latched;
        }
        let held = rebound.unwrap_or(self.held);
        let tool = if navigates { Some(MomentaryTool::Hand) } else { self.pick(held, mods) };
        self.picked_by_hand = !navigates && held.is_none() && tool.is_some();
        self.latched = tool;
        tool
    }

    fn pick(&self, held: Option<MomentaryCommands>, mods: Mods) -> Option<MomentaryTool> {
        match held {
            Some(held) => {
                let tool = MomentaryTool::from(held);
                Some(if tool == MomentaryTool::RotateView {
                    tool
                } else if mods.alt {
                    MomentaryTool::ZoomOut
                } else if tool == MomentaryTool::Hand && (mods.cmd || mods.ctrl) {
                    MomentaryTool::ZoomIn
                } else if tool == MomentaryTool::Hand && mods.shift && self.shift == MomentaryShift::RotateView {
                    MomentaryTool::RotateView
                } else {
                    tool
                })
            }
            // The selected Hand: Alt and Cmd at the press zoom, with the same latch as a held key.
            None if self.hand_selected && mods.alt => Some(MomentaryTool::ZoomOut),
            None if self.hand_selected && (mods.cmd || mods.ctrl) => Some(MomentaryTool::ZoomIn),
            None => None,
        }
    }

    /// The tool the host runs for `tool`, the momentary tool in effect: the set's Hand or Zoom, else `selected`.
    pub(crate) fn run_as<'t>(&'t mut self, tool: Option<MomentaryTool>, selected: &'t mut dyn CanvasTool) -> &'t mut dyn CanvasTool {
        match tool {
            Some(MomentaryTool::Hand) => &mut self.hand,
            Some(MomentaryTool::RotateView) => &mut self.rotate,
            Some(tool) => {
                self.zoom.out = tool.zooms_out();
                &mut self.zoom
            }
            None => selected,
        }
    }

    /// The momentary Hand while it glides after a flick.
    pub(crate) fn gliding_hand(&mut self) -> Option<&mut HandTool> {
        self.hand.is_gliding().then_some(&mut self.hand)
    }
}
