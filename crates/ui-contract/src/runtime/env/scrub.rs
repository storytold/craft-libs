//! Which drags scrub a value.

use super::EnvValue;

/// Which drags scrub a value, an `AppValues` env value.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, crate::contract::MemoProps)]
#[non_exhaustive]
pub enum ScrubDrags {
    /// The body of a field not in edit and a scrubbing side label scrub.
    #[default]
    FieldAndLabel,
    /// The side label only scrubs; a drag on the body selects text.
    LabelOnly,
    /// Number fields drag by a handle, which is the side label of a field with `NumberField::scrub_by_label` or the unit
    /// of one with `NumberField::scrub_by_unit`; a drag on the number selects text. The pointer is a hand and moves
    /// freely, and each 2 points of travel are one step of the field (ten with Shift, a tenth with Alt where the field
    /// shows it). A press of a step arrow is one edit until its release, however often it repeats, and an arrow at its
    /// end of the range is dimmed. A typed draft applies when a handle or an arrow is pressed; only the arrows of a field
    /// with `NumberField::applies_on_commit` step the draft instead. A mixed value takes neither. A readout
    /// (`NumberFace::Readout`) has no number to select and no drag on its body either: give it a handle. Other controls scrub
    /// as under [`LabelOnly`](Self::LabelOnly).
    Handle,
    /// Neither scrubs. A component's own scrub parts (a popup slider's chevron) are not affected.
    Off,
}

impl EnvValue for ScrubDrags {
    fn root() -> Self {
        ScrubDrags::default()
    }
}
