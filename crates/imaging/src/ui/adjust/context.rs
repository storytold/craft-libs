//! [`AdjustContext`], what every adjustment editor shares with its host, and the tone channels of
//! Levels and Curves ([`ToneSpace`], [`ToneChannel`], [`ToneChannels`]).

use std::sync::Arc;

use craft_behavior::{EditEvent, Mixed};
use craft_theme::Srgba;
use craft_ui::contract::{Bind, CommandSet};
use craft_ui::runtime::env::Label;
use craft_ui::runtime::memory::StageAccess;
use craft_ui::style::DataChannel;

use super::AdjustWords;
use crate::ui::histogram::ChannelColor;

/// Where an adjustment editor is shown and how its sliders look: one value for every editor.
///
/// ```
/// use craft_imaging::ui::adjust::AdjustContext;
/// // Image › Adjustments › Hue/Saturation, with Preferences › Interface › Dynamic Color Sliders on.
/// let dialog = AdjustContext::dialog(true);
/// assert!(dialog.is_dialog());
/// // The same editor on an adjustment layer in the Properties panel.
/// let panel = AdjustContext::properties(true).gray(true);
/// assert!(!panel.is_dialog() && panel.is_gray());
/// ```
// pc: crates/ui-egui/src/dialogs/adjust_editors.rs:105-124 `EditorCx` (`dialog`,
// `dynamic_color_sliders`, `gray`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct AdjustContext {
    dialog: bool,
    dynamic_color_sliders: bool,
    gray: bool,
}

impl AdjustContext {
    /// An editor in an Image › Adjustments dialog: the wheel over a slider steps it without focus. `dynamic` is
    /// Preferences › Interface › Dynamic Color Sliders: colour tracks on the colour sliders, the plain track when off.
    pub fn dialog(dynamic: bool) -> Self {
        Self { dialog: true, dynamic_color_sliders: dynamic, gray: false }
    }

    /// An editor in the Properties panel (an adjustment layer): the wheel steps only a focused or armed slider and
    /// scrolls the panel over the others. `dynamic` as in [`dialog`](Self::dialog).
    pub fn properties(dynamic: bool) -> Self {
        Self { dialog: false, dynamic_color_sliders: dynamic, gray: false }
    }

    /// A Grayscale (or Duotone, Bitmap) document: Levels and Curves list one Gray channel, the
    /// Neutral Gray picker is off, and Curves' ⌘-click on the image reads the grey mean.
    pub fn gray(mut self, gray: bool) -> Self {
        self.gray = gray;
        self
    }

    /// Whether the editor is in a dialog.
    pub fn is_dialog(&self) -> bool {
        self.dialog
    }

    /// Whether colour sliders draw their colour tracks.
    pub fn dynamic_color_sliders(&self) -> bool {
        self.dynamic_color_sliders
    }

    /// Whether the document is grey.
    pub fn is_gray(&self) -> bool {
        self.gray
    }

    /// `stops` when the colour tracks are on, else `None` (the plain track).
    // pc: crates/ui-egui/src/dialogs/adjust_editors/basic.rs:46 `track_stops`.
    pub fn track<'t>(&self, stops: &'t [Srgba]) -> Option<&'t [Srgba]> {
        self.dynamic_color_sliders.then_some(stops)
    }
}

/// The channel space a Levels or Curves value addresses.
// pc: crates/ui-egui/src/dialogs/adjust_editors.rs:127 `space_of`; engine `adjust_params.rs`
// `channel_keys`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ToneSpace {
    /// RGB (and Grayscale with [`AdjustContext::gray`]): the composite, then Red, Green, Blue.
    #[default]
    Rgb,
    /// CMYK: the composite, then Cyan, Magenta, Yellow, Black.
    Cmyk,
    /// Lab: Lightness, a, b; no composite.
    Lab,
}

/// One channel of a tone editor's Channel select.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ToneChannel {
    /// The composite of RGB ("RGB") or CMYK ("CMYK").
    Composite(ToneSpace),
    /// Red.
    Red,
    /// Green.
    Green,
    /// Blue.
    Blue,
    /// Cyan.
    Cyan,
    /// Magenta.
    Magenta,
    /// Yellow.
    Yellow,
    /// CMYK Black.
    Black,
    /// Lab Lightness.
    Lightness,
    /// Lab a.
    A,
    /// Lab b.
    B,
    /// The one channel of a grey document.
    Gray,
    /// A channel the host names, shown exactly as given (a user-named alpha channel, a layer mask
    /// or Quick Mask isolated in the Channels panel, storytold/photocraft#5335), in `color`.
    #[non_exhaustive]
    Named {
        /// The name as the host gave it.
        name: String,
        /// The channel's colour.
        color: ChannelColor,
    },
}

impl ToneChannel {
    /// A channel the host names, shown as `name` in `color`.
    pub fn named(name: impl Into<String>, color: ChannelColor) -> Self {
        Self::Named { name: name.into(), color }
    }

    /// The channel's curve and histogram colour: Red, Green, Blue, Cyan, Magenta, Yellow their own;
    /// the composite, Black, Lightness and Gray neutral; Lab a magenta and b yellow (as
    /// [`ChannelColor`] documents).
    // pc: crates/ui-egui/src/dialogs/adjust_editors/curves.rs:69 `hist_color`, :76 `bar_color`.
    pub fn color(&self) -> ChannelColor {
        match self {
            ToneChannel::Red => ChannelColor::Channel(DataChannel::Red),
            ToneChannel::Green => ChannelColor::Channel(DataChannel::Green),
            ToneChannel::Blue => ChannelColor::Channel(DataChannel::Blue),
            ToneChannel::Cyan => ChannelColor::Channel(DataChannel::Cyan),
            ToneChannel::Magenta | ToneChannel::A => ChannelColor::Channel(DataChannel::Magenta),
            ToneChannel::Yellow | ToneChannel::B => ChannelColor::Channel(DataChannel::Yellow),
            ToneChannel::Named { color, .. } => *color,
            ToneChannel::Composite(_) | ToneChannel::Black | ToneChannel::Lightness | ToneChannel::Gray => ChannelColor::Channel(DataChannel::Luma),
        }
    }

    /// The channel's name in the Channel select, from `words` ("RGB", "Red", "a"); a
    /// [`Named`](Self::Named) channel's own name.
    pub fn label(&self, words: &AdjustWords) -> Label {
        // pc: crates/ui-egui/src/dialogs/adjust_editors/curves.rs:18-41 `tone_channels` (the
        // labels), :50 `channel_picker_opts` (a user-typed name shown as entered).
        match self {
            ToneChannel::Composite(ToneSpace::Rgb) => words.rgb.clone(),
            ToneChannel::Composite(ToneSpace::Cmyk) => words.cmyk.clone(),
            ToneChannel::Composite(ToneSpace::Lab) | ToneChannel::Lightness => words.lightness.clone(),
            ToneChannel::Red => words.red.clone(),
            ToneChannel::Green => words.green.clone(),
            ToneChannel::Blue => words.blue.clone(),
            ToneChannel::Cyan => words.cyan.clone(),
            ToneChannel::Magenta => words.magenta.clone(),
            ToneChannel::Yellow => words.yellow.clone(),
            ToneChannel::Black => words.black.clone(),
            ToneChannel::A => words.lab_a.clone(),
            ToneChannel::B => words.lab_b.clone(),
            ToneChannel::Gray => words.gray.clone(),
            ToneChannel::Named { name, .. } => Label::from(name.clone()),
        }
    }
}

/// The channels a Levels or Curves panel lists, in Channel-select order; a histogram, a Levels
/// value or a curve of the host is addressed by the same index. The list is empty for an action whose target is
/// unresolved ([`listed`](Self::listed) with no channel); the panels then draw no Channel select.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ToneChannels {
    channels: Vec<ToneChannel>,
    gray: bool,
    isolated: bool,
    /// A document's whole list ([`of`](Self::of)) that has no composite before its components (Gray; Lab).
    components_only: bool,
}

impl ToneChannels {
    /// The channels of `space` (PhotoCraft's `tone_channels`, Photoshop's list):
    ///
    /// | Space | Channels |
    /// |---|---|
    /// | RGB | RGB, Red, Green, Blue |
    /// | RGB with `gray` | Gray |
    /// | CMYK | CMYK, Cyan, Magenta, Yellow, Black |
    /// | Lab | Lightness, a, b |
    pub fn of(space: ToneSpace, gray: bool) -> Self {
        // pc: crates/ui-egui/src/dialogs/adjust_editors/curves.rs:18-41 `tone_channels`.
        let channels = match space {
            ToneSpace::Rgb if gray => vec![ToneChannel::Gray],
            ToneSpace::Rgb => vec![ToneChannel::Composite(space), ToneChannel::Red, ToneChannel::Green, ToneChannel::Blue],
            ToneSpace::Cmyk => {
                vec![ToneChannel::Composite(space), ToneChannel::Cyan, ToneChannel::Magenta, ToneChannel::Yellow, ToneChannel::Black]
            }
            ToneSpace::Lab => vec![ToneChannel::Lightness, ToneChannel::A, ToneChannel::B],
        };
        let components_only = !matches!(channels.first(), Some(ToneChannel::Composite(_)));
        Self { gray: gray && space == ToneSpace::Rgb, channels, isolated: false, components_only }
    }

    /// One channel the host isolated (Image › Curves with one Channels-panel target selected,
    /// storytold/photocraft#5335): the select shows only it, Curves overlays no other channel, and the
    /// ⌘-click point and the pickers are the host's to refuse for a mask.
    pub fn isolated(channel: ToneChannel) -> Self {
        // pc: crates/ui-egui/src/dialogs/adjust_editors/curves.rs:251-270 (`isolated_curve`).
        Self { channels: vec![channel], gray: false, isolated: true, components_only: false }
    }

    /// The channels of a colour set the host isolated (Image › Curves with several Channels-panel targets
    /// selected, storytold/photocraft#5335), in Channel-select order: a combined entry (a neutral
    /// [`Named`](ToneChannel::Named) channel) and then the selected components. No entry is a composite, so Curves
    /// overlays no other channel.
    pub fn listed(channels: Vec<ToneChannel>) -> Self {
        Self { channels, gray: false, isolated: false, components_only: false }
    }

    /// The channels in order.
    pub fn as_slice(&self) -> &[ToneChannel] {
        &self.channels
    }

    /// How many channels there are.
    pub fn len(&self) -> usize {
        self.channels.len()
    }

    /// Whether the list is empty ([`listed`](Self::listed) with none); never for
    /// [`of`](Self::of) and [`isolated`](Self::isolated).
    pub fn is_empty(&self) -> bool {
        self.channels.is_empty()
    }

    /// Whether the list is a grey document's single Gray channel.
    pub fn is_gray(&self) -> bool {
        self.gray
    }

    /// Whether the list is one isolated channel ([`isolated`](Self::isolated)).
    pub fn is_isolated(&self) -> bool {
        self.isolated
    }

    /// Whether channel `index` is a composite (RGB or CMYK), over which Curves overlays the
    /// other channels' curves.
    pub fn is_composite(&self, index: usize) -> bool {
        matches!(self.channels.get(index), Some(ToneChannel::Composite(_)))
    }
}

/// Alt+2 to Alt+6, outside a text field, in an adjustment dialog with a Curves or Levels panel: picks an entry of
/// the Channel select. The first command is the composite's and the others the components' in order, so in a
/// document's list with no composite (Gray; Lab's Lightness, a, b) the first component is the second command's and
/// the first command picks nothing. A list the host isolated ([`ToneChannels::isolated`], [`ToneChannels::listed`])
/// is picked by position. A command with no entry in the panel's [`ToneChannels`] is consumed and changes nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, CommandSet)]
#[command(prefix = "adjustChannel", scope = "adjustChannel", whole_dialog)]
#[non_exhaustive]
pub enum ToneChannelCommands {
    /// The composite; the first entry of an isolated list.
    #[command(modal = "in_dialogs", label = "Channel 1", default = "Alt+2")]
    Channel1,
    /// The first component; the second entry of an isolated list.
    #[command(modal = "in_dialogs", label = "Channel 2", default = "Alt+3")]
    Channel2,
    /// The second component; the third entry of an isolated list.
    #[command(modal = "in_dialogs", label = "Channel 3", default = "Alt+4")]
    Channel3,
    /// The third component; the fourth entry of an isolated list.
    #[command(modal = "in_dialogs", label = "Channel 4", default = "Alt+5")]
    Channel4,
    /// The fourth component; the fifth entry of an isolated list.
    #[command(modal = "in_dialogs", label = "Channel 5", default = "Alt+6")]
    Channel5,
}

/// Alt+T, outside a text field, in an adjustment dialog with a Levels panel: presses the Options… button the panel
/// shows after its own Auto ([`LevelsPanel::auto_options`](super::LevelsPanel::auto_options)). Only that button
/// opens the scope, so in a panel without it (no Options…, Curves, Auto in the host's button column) the key goes
/// on to the next binding of its chord; in a disabled panel the press changes nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, CommandSet)]
#[command(prefix = "adjustAuto", scope = "adjustAuto", whole_dialog)]
#[non_exhaustive]
pub enum ToneAutoCommands {
    /// Options… after Auto.
    #[command(modal = "in_dialogs", label = "Auto Options", default = "Alt+T")]
    Options,
}

impl ToneChannelCommands {
    /// The commands in key order.
    const ALL: [ToneChannelCommands; 5] = [
        ToneChannelCommands::Channel1,
        ToneChannelCommands::Channel2,
        ToneChannelCommands::Channel3,
        ToneChannelCommands::Channel4,
        ToneChannelCommands::Channel5,
    ];

    /// The command's place in key order, 0 to 4: the entry's position in a list that starts with a composite.
    pub const fn index(self) -> usize {
        match self {
            ToneChannelCommands::Channel1 => 0,
            ToneChannelCommands::Channel2 => 1,
            ToneChannelCommands::Channel3 => 2,
            ToneChannelCommands::Channel4 => 3,
            ToneChannelCommands::Channel5 => 4,
        }
    }
}

impl ToneChannels {
    /// The entry `command` picks, `None` when the list has none for it: the entry at the command's place, counted from
    /// the composite a list of components only does not have.
    pub(super) fn entry_of(&self, command: ToneChannelCommands) -> Option<usize> {
        let at = command.index().checked_sub(usize::from(self.components_only))?;
        (at < self.len()).then_some(at)
    }

    /// The command that picks entry `at`, the inverse of [`entry_of`](Self::entry_of); `None` for an entry no command
    /// picks.
    pub(super) fn command_of(&self, at: usize) -> Option<ToneChannelCommands> {
        ToneChannelCommands::ALL.into_iter().find(|command| self.entry_of(*command) == Some(at))
    }
}

/// The shown channel the host keeps in `bind`, when it holds one.
pub(super) fn read_shown(bind: &mut Option<Bind<'_, usize>>, cx: &mut impl StageAccess) -> Option<usize> {
    match bind.as_mut()?.reborrow().read(cx)? {
        Mixed::Same(value) => Some(value),
        Mixed::Mixed => None,
    }
}

/// Stores `after` as the shown channel in `bind` when it differs from `before`; without a bind there is nothing to write.
pub(super) fn write_shown(bind: &mut Option<Bind<'_, usize>>, cx: &mut impl StageAccess, before: usize, after: usize) {
    if let (Some(bind), true) = (bind.as_mut(), before != after) {
        bind.reborrow().write(cx, &EditEvent::set(Mixed::Same(before), after, Arc::from("Channel"), None));
    }
}
