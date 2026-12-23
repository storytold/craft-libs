//! `Slider`, `RangeSlider`, `AngleDial`, `PointPicker` and `ThumbRow`, built on `ValueDrag`, and `ControlSkin`, the
//! painted looks dials and faders can take.

pub(crate) mod angle_dial;
pub(crate) mod point_picker;
pub(crate) mod range_slider;
pub(crate) mod skin;
pub(crate) mod slider;
pub(crate) mod thumb_row;
pub(crate) mod track;
mod words;

pub use crate::runtime::keys::{ScalarKeyPolicy, ScalarKeyTrigger};
pub use angle_dial::{
    AngleDial, AngleDialStyle, AngleOrientation, DialDrag, DialDragAxes, DialDragModifiers, DialDragThreshold, DialFill, DialLook, DialSize,
    DialTravel,
};
pub use craft_behavior::{DragModifier, DragModifiers};
pub use point_picker::{Backdrop, PointDrag, PointMark, PointPicker, PointPickerLeast, PointPickerStyle, PointPickerWords, SamePoint};
pub use range_slider::{RangeSlider, RangeSliderForm, RangeSliderStyle};
pub use skin::{ConsolePalette, ConsoleSkin, ControlSkin, DialFace, SkinCx, SkinPainter, SkinState, SliderHandle, SliderTrack};
pub use slider::{Slider, SliderCapLook, SliderFill, SliderStyle, SliderThumb, TrackPress};
pub use thumb_row::{
    Anchor, Follow, Neighbours, OffThumbs, Order, RowOp, RowRules, SpanEnd, SpanFace, SpanInk, Thumb, ThumbHold, ThumbOp, ThumbRow, ThumbRowOutput,
    ThumbRowStyle, ThumbSpan,
};
pub use track::{SliderScale, TAB_WIDTH_IN_HEIGHTS, TrackFace};
pub use words::ValueDragWords;

/// In the Shift-fine binding Command (Ctrl off macOS) takes a large step.
/// On macOS the key table reports Command+Arrow as a line or document
/// boundary. Home and End carry no command there and stay boundaries.
pub(crate) fn fine_arrow_move(
    mut movement: craft_behavior::NavMove,
    mut mods: craft_behavior::MoveMods,
    mac: bool,
) -> (craft_behavior::NavMove, craft_behavior::MoveMods) {
    use craft_behavior::{Granularity, NavMove};

    if mac && mods.lead {
        movement = match (movement, mods.by) {
            (NavMove::Start, Granularity::Line) => NavMove::Back,
            (NavMove::End, Granularity::Line) => NavMove::Forward,
            (NavMove::Start, Granularity::Document) => NavMove::Up,
            (NavMove::End, Granularity::Document) => NavMove::Down,
            _ => movement,
        };
    }
    if !mods.fine && matches!(movement, NavMove::Up | NavMove::Down | NavMove::Back | NavMove::Forward) {
        mods.fine = mods.extend;
        mods.extend = mods.lead && !mods.fine;
    }
    (movement, mods)
}
