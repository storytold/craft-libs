//! Form rows: `Field`, `FieldGroup` and `SliderField`.

pub(crate) mod field;
pub(crate) mod group;
pub(crate) mod slider_field;
#[cfg(feature = "suite")]
pub(crate) mod stories;
mod words;

#[allow(deprecated, reason = "the old name stays until it is removed")]
pub use field::ReadoutHeight;
pub use field::{Field, FieldRowStyle, Help};
pub use group::{FieldGroup, FieldGroupStyle};
pub use slider_field::{AfterSlider, FieldDecimals, SliderField, SliderFieldLayout, SliderFieldOutput, SliderFieldStyle};
