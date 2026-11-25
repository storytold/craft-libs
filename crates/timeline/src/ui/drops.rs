//! What the panes take dropped on them: the hovering [`DropHover`], the [`DropPreview`] a host's rule gives it and the
//! [`TimelineDrop`] a release reports.

use std::sync::Arc;

use craft_behavior::DropOperation;
use craft_ui::contract::Pointer;
use craft_ui::runtime::env::Label;
use egui::{Pos2, Rect};

use super::panel::TimelineRow;
use super::view::{Overlay, TimeAxis};
use crate::clips::SnapTargets;
use crate::model::{TrackId, TrackKind};
use crate::time::{Tick, TimeRange};

/// The hovering drop of one payload type `P`: the row (or a new track's kind), the frame-snapped time and the modifier
/// operation. OS files are the payload type `OsFiles`, so a host taking items and files registers twice.
#[derive(Debug)]
#[non_exhaustive]
pub struct DropHover<'p, P> {
    /// The payload being dragged.
    pub payload: &'p P,
    /// The row under the pointer.
    pub track: Option<TrackId>,
    /// The kind of the track a drop below the last row would add.
    pub new_track: Option<TrackKind>,
    /// The frame-snapped time under the pointer.
    pub at: Tick,
    /// The operation the modifiers ask for.
    pub op: DropOperation,
    /// The pointer.
    pub pointer: Pos2,
    /// The modifiers held in the running pass.
    pub mods: craft_keymap::Mods,
}

/// What a host's rule draws for a hovering drop: bands, an outline, a span with its cut, or a placeholder.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum DropPreview {
    /// Bands over rows or over a new track.
    Bands(Vec<DropBand>),
    /// An outline over a range of a track.
    #[non_exhaustive]
    Outline {
        /// The track.
        track: TrackId,
        /// The range outlined.
        range: TimeRange,
    },
    /// A span with its cut line and a label.
    #[non_exhaustive]
    Span {
        /// The track.
        track: TrackId,
        /// The span's range.
        range: TimeRange,
        /// Where the cut stands.
        cut: Tick,
        /// The span's label.
        label: Label,
    },
    /// An insertion point with a label.
    #[non_exhaustive]
    Placeholder {
        /// The track, or none for a new track.
        track: Option<TrackId>,
        /// The insertion time.
        at: Tick,
        /// The placeholder's label.
        label: Label,
    },
}

impl DropPreview {
    /// An outline over `range` of `track`.
    pub fn outline(track: TrackId, range: TimeRange) -> Self {
        let _ = (track, range);
        todo!("tl.T38")
    }

    /// A span over `range` of `track`, cut at `cut`, labelled `label`.
    pub fn span(track: TrackId, range: TimeRange, cut: Tick, label: impl Into<Label>) -> Self {
        let _ = (track, range, cut, label);
        todo!("tl.T38")
    }

    /// A placeholder at `at` on `track`, labelled `label`.
    pub fn placeholder(track: Option<TrackId>, at: Tick, label: impl Into<Label>) -> Self {
        let _ = (track, at, label);
        todo!("tl.T38")
    }
}

/// One band of a [`DropPreview::Bands`], a hover part keyed `<timeline key>.<part>`.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct DropBand {
    /// The track the band covers.
    pub track: Option<TrackId>,
    /// The kind of the new track the band stands for.
    pub new_track: Option<TrackKind>,
    /// The time range the band covers.
    pub range: TimeRange,
    /// A tag drawn on the band.
    pub tag: Option<Label>,
    /// The band's part name, for its automation key.
    pub part: Arc<str>,
}

impl DropBand {
    /// A band over `range`, named `part`, with no track, no new track and no tag.
    pub fn new(range: TimeRange, part: impl Into<Arc<str>>) -> Self {
        let _ = (range, part);
        todo!("tl.T38")
    }

    /// The track the band covers.
    pub fn track(self, track: TrackId) -> Self {
        let _ = (self, track);
        todo!("tl.T38")
    }

    /// The kind of the new track the band stands for.
    pub fn new_track(self, kind: TrackKind) -> Self {
        let _ = (self, kind);
        todo!("tl.T38")
    }

    /// A tag drawn on the band.
    pub fn tag(self, tag: impl Into<Label>) -> Self {
        let _ = (self, tag);
        todo!("tl.T38")
    }
}

/// A release over the panes: the payload and where it landed.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct TimelineDrop<P> {
    /// The dropped payload.
    pub payload: P,
    /// The row it landed on.
    pub track: Option<TrackId>,
    /// The kind of the new track it landed below the rows as.
    pub new_track: Option<TrackKind>,
    /// The frame-snapped time.
    pub at: Tick,
    /// The operation the modifiers asked for.
    pub op: DropOperation,
    /// The modifiers held at the release.
    pub mods: craft_keymap::Mods,
}

/// Registers a drop target for payloads of type `P` over `area`: its `accept` builds the [`DropHover`] and runs `rule`
/// (`None` refuses), its `mark` gives the drop mark, the bands go to `overlay`, and a release clones the payload into
/// the [`TimelineDrop`].
#[allow(dead_code)] // P3(timeline-w5): tl.T39
pub(crate) fn register<P: Clone + Send + Sync + 'static>(
    cx: &mut impl Pointer,
    rule: &dyn Fn(&DropHover<'_, P>) -> Option<DropPreview>,
    area: Rect,
    rows: &[TimelineRow],
    axis: &TimeAxis,
    targets: &SnapTargets,
    overlay: &Overlay,
) -> Option<TimelineDrop<P>> {
    let _ = (cx, rule, area, rows, axis, targets, overlay);
    todo!("tl.T39")
}
