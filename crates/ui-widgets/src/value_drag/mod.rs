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
pub use angle_dial::{AngleDial, AngleDialStyle, AngleOrientation, DialDrag, DialLook, DialSize};
pub use craft_behavior::{DragModifier, DragModifiers};
pub use point_picker::{Backdrop, PointDrag, PointMark, PointPicker, PointPickerLeast, PointPickerStyle, PointPickerWords, SamePoint};
pub use range_slider::{RangeSlider, RangeSliderForm, RangeSliderStyle};
pub use skin::{ConsolePalette, ConsoleSkin, ControlSkin, DialFace, SkinCx, SkinPainter, SkinState, SliderHandle, SliderTrack};
pub use slider::{Slider, SliderFill, SliderStyle, SliderThumb, TrackPress};
pub use thumb_row::{
    Anchor, Follow, Neighbours, OffThumbs, Order, RowOp, RowRules, SpanEnd, SpanFace, SpanInk, Thumb, ThumbHold, ThumbOp, ThumbRow, ThumbRowOutput,
    ThumbRowStyle, ThumbSpan,
};
pub use track::{SliderScale, TAB_WIDTH_IN_HEIGHTS, TrackFace};
pub use words::ValueDragWords;
