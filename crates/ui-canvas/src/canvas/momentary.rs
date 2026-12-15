//! Momentary tools, as in Photoshop: tools in effect only while a key is held.
//!
//! Space is the Hand while held, Cmd+Space (Ctrl+Space off the Mac) Zoom In, Alt+Space Zoom Out; Alt added to a held
//! Zoom In zooms out. Rotate View is a command of its own, and with [`MomentaryShift::RotateView`] Shift added to the
//! held Hand is Rotate View. The keys are the [`MomentaryCommands`] set (`Kind::Momentary`): the board fires a press when the
//! key goes down and a release when it comes up. The set is scoped to the canvas (`canvasView`), so the commands go
//! to the canvas that holds the key focus or surrounds it, else the one that held it last.
//! [`ToolHost::run`](super::ToolHost::run) takes them for its canvas and folds them into [`Momentary`], which picks
//! the tool for the pass; [`ToolHost::momentary`](super::ToolHost::momentary) runs that tool instead of the selected
//! one. An app plumbs nothing. A drag that began with a tool finishes with it. Space during a marquee or shape drag is the
//! tool's own key ([`ToolContext::held`](super::ToolContext::held)), and the host withholds it from the shortcuts then.
//!
//! With [`Momentary::taps`] on, the Hand's key pressed and let go with nothing between is a [`HandTap`]: a document
//! view moves a screen for it, a screen back with Shift ([`ToolHostResponse::hand_tap`](super::ToolHostResponse::hand_tap)).

use super::CanvasTool;
use super::navigate::NavigationOptions;
use super::tools::{HandTool, RotateViewTool, ZoomTool};
use crate::runtime::commands::FirePhase;
use craft_keymap::{Key, Mods};

/// The commands that put a tool in effect while their key is held. They are scoped like [`ViewCommands`](super::ViewCommands): a canvas is
/// an instance of the one `canvasView` scope, and a full-window dialog's canvas leaves it to the dialog. They fire
/// inside a dialog, so Space pans a full-window dialog's canvas.
#[derive(Clone, Copy, Debug, PartialEq, Eq, craft_ui_macros::CommandSet)]
#[command(prefix = "canvasMomentary", scope = "canvasView")]
#[non_exhaustive]
pub enum MomentaryCommands {
    /// The Hand tool while the key is held. While it is held, the keys of the `canvasHand` scope come before every
    /// other scope's: an app binds there what a key does with the Hand held (Photoshop's Space+F). An app that turns
    /// [`Momentary::taps`] on and wants a tap back gives this command Shift+Space as well.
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

/// A tap of the Hand's key ([`Momentary::taps`]): pressed and let go with no pointer press, drag or Cmd, Ctrl or Alt
/// between. A document view moves a screen for it, as for Page Down, and a screen back for [`HandTap::Back`], as for
/// Page Up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum HandTap {
    /// The key alone: a screen on.
    Forward,
    /// The key with Shift: a screen back.
    Back,
}

/// Where a tap of the Hand's key stands.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Tap {
    /// No tap is in progress.
    #[default]
    Idle,
    /// The key went down this pass; the pass's modifiers decide whether it can be a tap.
    Pressed,
    /// The key is down and still a tap.
    Armed(HandTap),
    /// The key of an armed tap came up this pass; the pass's modifiers decide whether it was a tap (Cmd that comes
    /// down in the release's own pass makes it none).
    Ending(HandTap),
    /// The key went down and came up within one pass; the pass's modifiers decide whether it was a tap.
    Released,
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
    /// The key that started the current hold, once the board has named it.
    held_key: Option<Key>,
    /// The tool the last pass without a gesture chose: the one a drag keeps.
    latched: Option<MomentaryTool>,
    hand: HandTool,
    zoom: ZoomTool,
    rotate: RotateViewTool,
    /// What a held Shift does to the Hand.
    shift: MomentaryShift,
    /// The selected tool is the Hand: Cmd and Alt at a press then give Zoom In and Zoom Out.
    hand_selected: bool,
    /// Whether a tap of the Hand's key is reported ([`Momentary::taps`]).
    taps: bool,
    /// The tap in progress.
    tap: Tap,
    /// The tap that ended, until [`Momentary::take_tap`] takes it.
    tapped: Option<HandTap>,
    /// The modifiers of the chord whose press started the tap in progress (Shift+Space is a tap back), when the press
    /// came with its chord ([`fired_by`](Self::fired_by)); [`fired`](Self::fired) leaves the tap's Shift to the pass.
    press_mods: Option<Mods>,
}

impl Momentary {
    /// The momentary tools under `options`. The Zoom tool reads the document's size from the canvas's space.
    pub fn new(options: NavigationOptions) -> Self {
        Momentary {
            held: None,
            held_from_key: false,
            held_key: None,
            latched: None,
            hand: HandTool::new(options).lent(),
            zoom: ZoomTool::new(options).lent(),
            rotate: RotateViewTool::default(),
            shift: MomentaryShift::Hand,
            hand_selected: false,
            taps: false,
            tap: Tap::Idle,
            tapped: None,
            press_mods: None,
        }
    }

    /// What a held Shift does to the momentary Hand: with [`MomentaryShift::RotateView`], Hand and Shift give the Rotate
    /// View tool.
    #[must_use]
    pub fn shift(mut self, shift: MomentaryShift) -> Self {
        self.shift = shift;
        self
    }

    /// Whether a tap of the Hand's key is a [`HandTap`], which a document view moves a screen for. Off by default: an
    /// editor that only pans with the held key leaves it off. Only a press of the key starts a tap: a hold that begins
    /// with the key's repeats (its press went to something else) is none, nor is one that a pointer press, a drag, the
    /// host's navigation or Cmd, Ctrl or Alt joins, nor Shift when it turns the Hand into Rotate View. Turning taps off
    /// ends the tap in progress and drops one not yet taken.
    ///
    /// A tap back is a tap whose press carries Shift, so it needs Shift+Space to hold the Hand. The Hand's only default
    /// is Space, so that apps that leave taps off keep Shift+Space for their own commands: an app that turns taps on
    /// gives the Hand both chords with `AppCatalog::replace_defaults`.
    #[must_use]
    pub fn taps(mut self, taps: bool) -> Self {
        self.taps = taps;
        if !taps {
            self.cancel_tap();
        }
        self
    }

    /// Takes the tap of the Hand's key that ended, if any ([`taps`](Self::taps)). [`ToolHost::run`](super::ToolHost::run)
    /// takes it for its canvas and reports it.
    pub fn take_tap(&mut self) -> Option<HandTap> {
        self.tapped.take()
    }

    /// Ends the tap in progress: something joined the held key (a press on the canvas), or its release is not the
    /// user's (the window lost focus).
    pub(crate) fn cancel_tap(&mut self) {
        self.tap = Tap::Idle;
        self.tapped = None;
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

    /// Takes a fired momentary command: a press puts its tool in effect, a release ends it.
    pub fn fired(&mut self, command: MomentaryCommands, phase: FirePhase) {
        self.fire(command, phase, None);
    }

    /// Takes a fired momentary command, with the modifiers of its chord when the caller has them (`chord`).
    fn fire(&mut self, command: MomentaryCommands, phase: FirePhase, chord: Option<Mods>) {
        let mods = chord.unwrap_or(Mods::NONE);
        let hand = command == MomentaryCommands::Hand;
        self.held_from_key = false;
        if phase != FirePhase::Repeat || self.held != Some(command) {
            self.held_key = None;
        }
        match phase {
            FirePhase::Press => {
                self.held = Some(command);
                self.tap = if self.taps && hand { Tap::Pressed } else { Tap::Idle };
                self.press_mods = chord;
            }
            // A repeat keeps the hold, and a tap in progress; a hold that begins with repeats starts none.
            FirePhase::Repeat => self.held = Some(command),
            FirePhase::Release => {
                self.held = None;
                // The pass settles the release ([`settle_tap`](Self::settle_tap)): its modifiers can still end the tap.
                // Cmd, Ctrl or Alt that the release itself carries ends it too, though let go before the pass, and so
                // does Shift when it turns the Hand into Rotate View.
                let rotates = mods.shift && self.shift == MomentaryShift::RotateView;
                let joined = mods.cmd || mods.ctrl || mods.alt || rotates;
                self.tap = match self.tap {
                    Tap::Armed(tap) if hand && !joined => Tap::Ending(tap),
                    Tap::Pressed if hand && !joined => Tap::Released,
                    _ => Tap::Idle,
                };
            }
        }
    }

    /// [`fired`](Self::fired) with `mods`, the modifiers of the chord that fired it, noting whether a key fired it. The
    /// press's modifiers count toward a tap with the pass's, and its Shift alone sets the tap's direction (Shift+Space
    /// is a tap back even when the pass's pointer saw no Shift, and Space with Shift pressed after it in the same pass
    /// is a tap on). Only a key's hold ends once its key is no longer down.
    pub(crate) fn fired_by(&mut self, command: MomentaryCommands, phase: FirePhase, mods: Mods, from_key: bool) {
        self.fire(command, phase, Some(mods));
        self.held_from_key = from_key && self.held.is_some();
    }

    /// Returns the held command if a key started it.
    pub(crate) fn key_held(&self) -> Option<MomentaryCommands> {
        self.held.filter(|_| self.held_from_key)
    }

    /// Notes `key` as the key that started the current key hold, unless one is already noted.
    pub(crate) fn note_key(&mut self, key: Key) {
        if self.key_held().is_some() && self.held_key.is_none() {
            self.held_key = Some(key);
        }
    }

    /// The key that started the current key hold, if the board named it.
    pub(crate) fn held_key(&self) -> Option<Key> {
        self.held_key.filter(|_| self.key_held().is_some())
    }

    /// The tool for this pass with `mods` held. Modifiers pressed after the key still count, in any order: Cmd turns
    /// the Hand into Zoom In, and Alt turns either into Zoom Out. While `in_gesture` (a drag runs), the tool of the
    /// pass before keeps the drag, whatever the keys do.
    pub fn tool(&mut self, mods: Mods, in_gesture: bool) -> Option<MomentaryTool> {
        self.tool_holding(None, false, mods, in_gesture)
    }

    /// [`tool`](Self::tool) with `injected`, the command that the keys injected input holds with no key event
    /// ([`ToolInput::hold`](super::ToolInput::hold)) run through the keymap: it counts before the command whose window
    /// key is down, as the real key would. With `navigates` ([`ToolHost::navigates`](super::ToolHost::navigates)) the
    /// Hand is in effect whatever the keys hold.
    pub(crate) fn tool_holding(
        &mut self,
        injected: Option<MomentaryCommands>,
        navigates: bool,
        mods: Mods,
        in_gesture: bool,
    ) -> Option<MomentaryTool> {
        self.settle_tap(navigates, mods, in_gesture);
        if in_gesture {
            return self.latched;
        }
        let tool = if navigates { Some(MomentaryTool::Hand) } else { self.pick(injected.or(self.held), mods) };
        self.latched = tool;
        tool
    }

    /// Moves the tap on with the pass's `mods`: the press of the pass becomes a tap (back with Shift) unless Cmd, Ctrl
    /// or Alt is held, Shift turns the Hand into Rotate View, the host navigates or a drag runs; a tap in progress ends
    /// for the same reasons.
    fn settle_tap(&mut self, navigates: bool, mods: Mods, in_gesture: bool) {
        // The press's own chord counts while the press is being settled.
        let mods = if matches!(self.tap, Tap::Pressed | Tap::Released) {
            let press = self.press_mods.unwrap_or(Mods::NONE);
            Mods { cmd: mods.cmd || press.cmd, ctrl: mods.ctrl || press.ctrl, alt: mods.alt || press.alt, shift: mods.shift || press.shift }
        } else {
            mods
        };
        let rotates = mods.shift && self.shift == MomentaryShift::RotateView;
        let still = !(mods.cmd || mods.ctrl || mods.alt || rotates || navigates || in_gesture);
        // The direction is Shift at the press: the press's chord when it came with one, else the pass's.
        let back = self.press_mods.map_or(mods.shift, |press| press.shift);
        let tap = if back { HandTap::Back } else { HandTap::Forward };
        self.tap = match self.tap {
            Tap::Pressed if still => Tap::Armed(tap),
            Tap::Armed(armed) if still => Tap::Armed(armed),
            Tap::Ending(armed) if still => {
                self.tapped = Some(armed);
                Tap::Idle
            }
            Tap::Released if still => {
                self.tapped = Some(tap);
                Tap::Idle
            }
            _ => Tap::Idle,
        };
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
