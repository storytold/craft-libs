//! What one paint pass records for later steps: text elision, the first baseline and the faces painted.

use crate::runtime::memory::sub;
use craft_behavior::{EditEvent, PartRef};
use egui::Id;

/// What `Draw` calls record. Step 16 reads the elided text and step 17 the baseline.
#[derive(Debug, Default)]
#[doc(hidden)]
pub struct PaintRecord {
    /// A face dropped its label, as a compact group level drops an inline one: the label is no tooltip text.
    pub label_dropped: bool,
    /// The full text of the first elided run, shown as the tooltip and accessible name when no tooltip is set.
    pub elided: Option<String>,
    /// The screen y of the first text's baseline; step 17 turns it into a distance from the component's top, which
    /// `LabelColumn` aligns a row label to next frame.
    pub baseline: Option<f32>,
    /// The screen y of the component's line where it set one (`Draw::line_center`): a row label lines up with it in
    /// place of the baseline.
    pub(crate) line_center: Option<f32>,
    /// The faces painted this frame.
    pub faces: Vec<FaceRecord>,
    /// The full text of the first run each face painted this frame cut, by its part: the tooltip of a part with no
    /// tooltip of its own while the pointer or the keyboard is on it, when the component has none either.
    pub cut_faces: Vec<(PartRef, String)>,
    /// Child edits adopted with `cx.adopt`, read at step 15.
    pub adopted: Vec<Adopted>,
    /// The corners of the component's surface, which a faded component's veil takes; square without a surface.
    pub(crate) surface_radius: egui::CornerRadius,
    /// Where a faded component's veil sits in its layer's paint list, so a later paint range of the component moves
    /// it to that range's end and one veil covers all the component paints.
    pub(crate) veil: Option<egui::layers::ShapeIdx>,
    /// The row group the component's children join (`Cx::host_row_children`).
    pub(crate) row_group: Option<Id>,
    /// The primary clicks reported by selection parts in this pass.
    pub(crate) selection_clicks: Vec<(PartRef, crate::runtime::pointer::SelectionClick)>,
}

/// An adopted child event with its value type erased, queued in the paint record and read back at step 15.
#[doc(hidden)]
pub struct Adopted {
    event: Box<dyn std::any::Any>,
    /// Its commit ended a drag.
    drag_ended: bool,
}

impl Adopted {
    pub(crate) fn new<T: 'static>(event: EditEvent<T>, drag_ended: bool) -> Self {
        Adopted { event: Box::new(event), drag_ended }
    }

    /// The event, when it carries values of type `T`, and whether its commit ended a drag.
    pub(crate) fn take<T: 'static>(self) -> Option<(EditEvent<T>, bool)> {
        self.event.downcast::<EditEvent<T>>().ok().map(|event| (*event, self.drag_ended))
    }
}

impl std::fmt::Debug for Adopted {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Adopted")
    }
}

/// A face painted this frame with the facts its component's `access` declared; step 16 fills the part's
/// sub-node from it.
#[derive(Debug, Clone, PartialEq)]
#[doc(hidden)]
pub struct FaceRecord {
    /// The part the face looks for.
    pub part: PartRef,
    /// The name the face's `access` declared (a `Kbd` names itself by its chord spoken), with `Name::FromLabel` and an
    /// empty text resolved to the instance's label, the full text when elided.
    pub name: crate::runtime::access::Name,
    /// The face's value flags.
    pub flags: crate::style::Flags,
    /// The face's role.
    pub role: crate::runtime::access::Role,
    /// The face's numeric value, from its `access`.
    pub numeric: Option<crate::runtime::access::Numeric>,
    /// The face's explicit expanded state, `false` when closed.
    pub expanded: Option<bool>,
    /// Whether the face is enabled: a disabled face makes its part's sub-node disabled.
    pub enabled: bool,
    /// The screen y of the face's first text baseline, which the composite's record takes when it has none yet.
    pub baseline: Option<f32>,
    /// The face's value text, from its `access`; step 16 gives it to the part's sub-node.
    pub value: Option<String>,
    /// The face's colour, from its `access`; step 16 gives it to the part's sub-node.
    pub color: Option<craft_theme::Srgba>,
    /// The face's orientation, from its `access`; step 16 gives it to the part's sub-node.
    pub orientation: Option<craft_behavior::Axis>,
    /// Whether the face's axis keeps its left-to-right order (`Props::ltr_axis`); step 16 gives it to the part's
    /// sub-node.
    pub(crate) ltr_axis: bool,
}

/// The base id of the face painted for `part` of the composite `id`: owned by the composite, so the face's hover
/// and press animations key by it.
pub(crate) fn face_id(composite: Id, part: PartRef) -> Id {
    sub(composite, ("face", part))
}
