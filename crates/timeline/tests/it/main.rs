//! The integration tests of craft-timeline, folded into the lib's test target: the screen tests, and with
//! the `xml` and `otio` features the interchange round trips.

pub(crate) mod angles;
pub(crate) mod cell_cursor;
pub(crate) mod clip_handles;
pub(crate) mod drops;
#[cfg(all(feature = "xml", feature = "otio"))]
pub(crate) mod fcp7;
#[cfg(all(feature = "xml", feature = "otio"))]
pub(crate) mod fcpxml;
#[cfg(all(feature = "xml", feature = "otio"))]
pub(crate) mod fcpxml_titles;
pub(crate) mod features;
pub(crate) mod graph;
pub(crate) mod grid;
pub(crate) mod header_layout;
pub(crate) mod lanes;
#[cfg(all(feature = "xml", feature = "otio"))]
pub(crate) mod otio;
pub(crate) mod panel;
pub(crate) mod point_markers;
pub(crate) mod property_rows;
pub(crate) mod render_queue;
pub(crate) mod ruler;
pub(crate) mod script;
pub(crate) mod slip;
#[cfg(all(feature = "xml", feature = "otio"))]
mod support;
pub(crate) mod thumbnails;
pub(crate) mod timecode;
pub(crate) mod track_groups;
pub(crate) mod transition;
pub(crate) mod transport;
pub(crate) mod trim;
pub(crate) mod value_line;
pub(crate) mod view;
pub(crate) mod waveform;
