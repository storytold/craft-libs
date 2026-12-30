//! The library values the env carries: scale, motion policy, arena id and the component set.

use super::EnvValue;
use craft_behavior::{ColumnKey, MotionMode};
use craft_platform::appearance::CaretBlink;
use craft_theme::MotionTokens;
use egui::Id;
use std::hash::Hash;

/// The interface scale: pixels per point.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct Scale(pub f32);

impl Scale {
    /// `pixels_per_point` pixels per point.
    pub const fn new(pixels_per_point: f32) -> Self {
        Scale(pixels_per_point)
    }
}

impl Default for Scale {
    fn default() -> Self {
        Scale(1.0)
    }
}

/// Where the root's interface scale comes from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ScaleChoice {
    /// The root's `scale` over the display's own scale: a text size the window's scale carries is taken out of it.
    #[default]
    Set,
    /// The root's `scale` over the window's own scale as it is, with any text size it carries: a scale of 1 draws at
    /// the window's native pixels per point.
    OverWindow,
    /// The OS's text scale ([`system_text_scale`](super::system_text_scale)) within 50–250%, else 100%: the interface
    /// follows the desktop's text size, as contrast and motion follow the OS under their `System` choices.
    System,
}

/// The user's wheel multipliers: `line` for notches, `point` for touchpad deltas. Distinct from
/// [`WheelScope`](super::WheelScope), which says who takes the wheel, not how far it moves.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct WheelSpeed {
    /// The multiplier for line (notch) scrolling.
    pub line: f32,
    /// The multiplier for point (touchpad) scrolling.
    pub point: f32,
}

impl WheelSpeed {
    /// The multipliers for line (notch) and point (touchpad) scrolling.
    pub const fn new(line: f32, point: f32) -> Self {
        WheelSpeed { line, point }
    }
}

impl Default for WheelSpeed {
    fn default() -> Self {
        WheelSpeed { line: 1.0, point: 1.0 }
    }
}

/// Code pages that decode Alt+numpad codes; the app sets them from the system locale.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct AltCodePages {
    /// The ANSI code page, for codes typed with a leading zero.
    pub ansi: u16,
    /// The OEM code page, for codes typed without one.
    pub oem: u16,
}

impl AltCodePages {
    /// The ANSI and OEM code pages.
    pub const fn new(ansi: u16, oem: u16) -> Self {
        AltCodePages { ansi, oem }
    }
}

impl Default for AltCodePages {
    fn default() -> Self {
        AltCodePages { ansi: 1252, oem: 437 }
    }
}

/// The digits that start an Alt code on Windows and Linux when typed with Alt held.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum AltCodeKeys {
    /// The keypad digits and the top-row digits.
    #[default]
    AllDigits,
    /// The keypad digits only, the ones Windows composes codes from. A top-row Alt+digit stays a key press: the app's
    /// shortcuts can take it, and a focused text field types the digit's own text. A keypad digit starts or extends a
    /// code also when a chord of the key target or a capture (`keys::capture`) claims its Alt+digit.
    Keypad,
}

/// The motion mode in effect, carried in `Env.motion`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct MotionPolicy {
    /// The level animations run at.
    pub mode: MotionMode,
    /// The durations and curves of the theme's motions; reduced motion keeps them.
    pub tokens: MotionTokens,
    /// How a text caret blinks where `mode` lets it: the system's setting, or [`CaretBlink::DEFAULT`] where the system
    /// gives none. Read through `Driver::blink` only, which notes the read (`Input::Caret`).
    pub(crate) caret: CaretBlink,
}

impl MotionPolicy {
    /// The policy that runs animations at `mode` with `tokens`, and blinks a caret at [`CaretBlink::DEFAULT`].
    pub const fn new(mode: MotionMode, tokens: MotionTokens) -> Self {
        Self { mode, tokens, caret: CaretBlink::DEFAULT }
    }
}

/// The id of an arena, carried in `Env.arena`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct ArenaId(pub Id);

impl ArenaId {
    /// The arena whose id is `id`.
    pub const fn new(id: Id) -> Self {
        ArenaId(id)
    }
}

/// Where a column's content sits.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ColumnAlign {
    /// At the start edge.
    #[default]
    Start,
    /// At the end edge.
    End,
}

/// Where the collection holds a primary press on a row, within slop, or the press a part of the row holds.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum RowPressed {
    /// On the row's own area.
    Row,
    /// On the cell of this toggle column, which the press flips.
    Cell(ColumnKey),
    /// On a part of the item that took the press itself (a row's trailing button).
    #[non_exhaustive]
    Part {
        /// The row held the lead when the press began: a press on a part moves the lead to its row.
        was_lead: bool,
    },
}

/// Set by a bar for its body: its fields put `space.gap.item` between a caption and the control, a vertical divider
/// takes a box wider than its line, a select fits its widest entry up to a field length, a rule shows only with the
/// member after it, and a row too long for its room narrows its last units first. A layer or pane opened from the bar
/// starts without it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, crate::contract::MemoProps)]
#[doc(hidden)]
pub struct InBar(pub bool);

impl EnvValue for InBar {
    const AFFECTS_STYLE: bool = true;

    fn root() -> Self {
        InBar(false)
    }

    fn style_hash(&self) -> Option<u64> {
        use std::hash::{Hash as _, Hasher as _};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        self.hash(&mut hasher);
        Some(hasher.finish())
    }
}

impl super::StyleValue for InBar {}

/// Set by a dialog's footer for the content at its start edge, which stands in the row of the dialog's buttons: a push
/// button in one line there is as high as they are, and its width stays its own. A layer opened from the footer starts
/// without it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, crate::contract::MemoProps)]
#[doc(hidden)]
pub struct InDialogButtonRow(pub bool);

impl EnvValue for InDialogButtonRow {
    const AFFECTS_STYLE: bool = true;

    fn root() -> Self {
        InDialogButtonRow(false)
    }

    fn style_hash(&self) -> Option<u64> {
        use std::hash::{Hash as _, Hasher as _};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        self.hash(&mut hasher);
        Some(hasher.finish())
    }
}

impl super::StyleValue for InDialogButtonRow {}

/// Set for a region whose controls act on something else that holds the keyboard: a pointer press on one of them
/// leaves key focus where it is, so the keys go on reaching what the control acted on, and a menu or list it opens
/// gives the focus back there. A panel group's header tools, whose commands work on the panel's body. A control that
/// takes typed letters still takes focus, as does a component whose keys work on itself (`PRESS_TAKES_FOCUS`: a menu
/// bar in a tool bar). Tab and a keyboard press reach the controls as before. A layer opened from
/// the region starts without it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, EnvValue, crate::contract::MemoProps)]
#[non_exhaustive]
pub struct PressKeepsFocus(pub bool);

impl PressKeepsFocus {
    /// The region's presses keep the focus where it is when `keeps` is true.
    pub const fn new(keeps: bool) -> Self {
        PressKeepsFocus(keeps)
    }
}

/// Set for a region whose Enter belongs to the dialog around it: Enter after a click on one of its controls presses the
/// dialog's default button. A pointer press on a control that leaves Enter alone (a checkbox) moves key focus to it, so
/// a text field that takes Enter for itself (a search field that drives a list) does not keep the keys. A closed
/// dropdown leaves Enter to the dialog; Space and Alt+Down still open it, and Enter in its open list still picks. A
/// button keeps its own Enter. A layer opened from the region starts without it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, EnvValue, crate::contract::MemoProps)]
#[non_exhaustive]
pub struct EnterConfirms(pub bool);

impl EnterConfirms {
    /// The region leaves Enter to its dialog when `confirms` is true.
    pub const fn new(confirms: bool) -> Self {
        EnterConfirms(confirms)
    }
}

/// The component set: an app sets it on its root (`RootEnv::set`) and a container may set another for its subtree
/// (`Overrides::values`); every window, layer and popup opened inside takes the scope's. A component with variants
/// reads it in `style` (`StyleCx::set`) and maps it to one of them. It is in the style key, so a change restyles as a
/// theme or density change does.
impl EnvValue for craft_theme::ComponentSet {
    const AFFECTS_STYLE: bool = true;

    fn root() -> Self {
        craft_theme::ComponentSet::default()
    }

    fn style_hash(&self) -> Option<u64> {
        use std::hash::Hasher as _;
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        self.hash(&mut hasher);
        Some(hasher.finish())
    }
}

impl super::StyleValue for craft_theme::ComponentSet {}

/// Where a shell pane sits.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, crate::contract::MemoProps)]
#[non_exhaustive]
pub enum PaneEdge {
    /// What the edge panes leave.
    #[default]
    Center,
    /// The start edge: left in reading order, right under right-to-left.
    Start,
    /// The end edge.
    End,
    /// The top edge.
    Top,
    /// The bottom edge.
    Bottom,
}

/// The screen rect the popups opened in an env are contained in, and the popups opened from those: the menus of a menu
/// bar stay below the bar. `None`, the root's, lets popups take the whole safe rect.
#[derive(Clone, Copy, Debug, Default, PartialEq, crate::contract::MemoProps)]
#[non_exhaustive]
pub struct PopupRegion(pub Option<egui::Rect>);

impl PopupRegion {
    /// Popups contained in `region`; `None` lets them take the whole safe rect.
    pub fn new(region: Option<egui::Rect>) -> Self {
        PopupRegion(region)
    }
}

impl crate::runtime::env::EnvValue for PopupRegion {
    const KEYED_WHEN_READ: bool = true;

    fn root() -> Self {
        PopupRegion(None)
    }
}

/// Where a dialog opens as a window of its own: on every desktop ([`Everywhere`](Self::Everywhere), the default) or
/// only on macOS ([`MacOnly`](Self::MacOnly)). Set it in `RootEnv::values` to give one app source a per-OS mount
/// policy; a narrower scope can restore the default. It shapes what a dialog's viewport mount asks for: on a desktop
/// the policy excludes, the dialog keeps the layer the mount falls back to, title row and all. The mount a dialog
/// takes and an app's own gates on where its dialogs will show both read [`dialog_windows_open`], so the two cannot
/// disagree.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, EnvValue, crate::contract::MemoProps)]
#[non_exhaustive]
pub enum DialogWindows {
    /// In a window of its own on every desktop where viewports are available.
    #[default]
    Everywhere,
    /// In a window of its own on macOS only; on other desktops the dialog shows on the layer its viewport mount
    /// falls back to, so one app source gives native own windows on macOS and today's in-layer dialog elsewhere.
    MacOnly,
}

/// Whether the dialog window policy ([`DialogWindows`]) lets a dialog-class viewport mount open a window of its own
/// in `env`'s scope: always under `Everywhere`, on macOS alone under `MacOnly`. A dialog's mount and an app's gate on
/// where the dialog will show read this same rule, with the env of the scope the dialog shows in.
pub fn dialog_windows_open(env: &super::Env) -> bool {
    env.get::<DialogWindows>() != DialogWindows::MacOnly || env.view().os() == craft_host::target::Os::Mac
}
