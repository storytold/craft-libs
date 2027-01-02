//! The context types (1.5): `CxCore`, `Cx`, `BodyCx`, `ItemCx`, `MeasureCx`, `PartsCx` and `PartBuilder`, and the
//! chapter traits implemented on them.

mod access;
mod body;
mod commands;
mod context;
mod drives;
mod edit;
mod focus;
mod item;
mod measure;
mod parts;
mod pointer;
mod scroll;
mod styled;
mod words;

pub use access::Accessible;
pub use body::BodyCx;
pub(crate) use body::{BodyOwner, RegionShare};
pub use context::{Activation, Cx, CxCore};
pub(crate) use context::{RecordedText, Under, child_env, paint_in_axis_order};
pub use edit::Edit;
pub(crate) use edit::{ValueCx, block_canceled_wheel_run, gesture_key};
pub use focus::Focus;
pub use item::{ItemCx, ItemOpener};
pub(crate) use measure::KeptMeasures;
pub use measure::MeasureCx;
pub(crate) use parts::{Decls, PartExtras, PartKeys, Toggle};
pub use parts::{PartBuilder, PartsCx};
pub(crate) use pointer::write_cursor;
pub use pointer::{DragEnd, Pointer};
#[doc(hidden)]
pub use scroll::{END_ARROW, START_ARROW};
pub(crate) use scroll::{HeldScroll, ScrollDecl, ScrollMove, scroll_moves};
pub use scroll::{THUMB, THUMB_END, THUMB_START};
pub use styled::Styled;
pub use words::WordSetCx;
