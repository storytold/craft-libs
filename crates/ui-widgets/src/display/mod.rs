//! Display and status components: `AppIcon`, `Badge`, `Lamp`, `Kbd`, `Progress`, `PlaceholderBlock`, `Spinner`, `StatusCard`, `TargetMark`, `Text`, `Icon`, `Picture` and `Divider`.
//!
//! None of them takes input or a Tab stop. A tooltip, or a label no text paints, gives the root a hover sense so the
//! tooltip can show.

pub(crate) mod app_icon;
pub(crate) mod badge;
pub(crate) mod divider;
mod empty_face;
pub(crate) mod icon;
pub(crate) mod inspect_overlay;
pub(crate) mod kbd;
pub(crate) mod lamp;
pub(crate) mod picture;
pub(crate) mod placeholder_block;
pub(crate) mod progress;
pub(crate) mod spinner;
pub(crate) mod status_card;
pub(crate) mod target_mark;
pub(crate) mod target_note;
pub(crate) mod text;
mod words;

pub use app_icon::{AppIcon, AppIconSize, AppIconStyle};
pub use badge::{Badge, BadgeShape, BadgeStyle};
pub use divider::{Divider, DividerRoom, DividerStyle};
pub use empty_face::EmptyFace;
pub(crate) use empty_face::empty_edge;
pub use icon::{Icon, IconExtent, IconStyle};
pub use inspect_overlay::{InspectLayers, InspectOverlay, InspectOverlayStyle};
pub use kbd::{ChordWrite, Kbd, KbdStyle};
pub use lamp::{Lamp, LampStyle};
pub use picture::{Picture, PictureSize, PictureStyle};
pub use placeholder_block::{PlaceholderBlock, PlaceholderBlockStyle, PlaceholderSize};
pub use progress::{Progress, ProgressStyle, bar_fill, bar_track, bar_well};
pub use spinner::{Spinner, SpinnerSize, SpinnerStyle};
pub use status_card::{StatusCard, StatusCardStyle, StatusCardTitleSize};
pub use target_mark::{TargetMark, TargetMarkStyle};
pub use target_note::{TargetNote, TargetNoteStyle};
#[allow(deprecated, reason = "the old name stays until no app uses it")]
pub use text::grown_role;
pub(crate) use text::row_for;
pub use text::{Elide, Shade, Text, TextStyle, grown_look};
pub use words::DisplayWords;

use crate::contract::Common;
use craft_behavior::Sense;

/// The sense of a display leaf: hover when the instance has a tooltip or `label_is_tip` says its label is shown
/// as one, nothing otherwise.
fn display_sense(common: &Common, label_is_tip: bool) -> Sense {
    if common.tooltip.is_some() || (label_is_tip && !common.label.as_str().is_empty()) { Sense::HOVER } else { Sense::empty() }
}
