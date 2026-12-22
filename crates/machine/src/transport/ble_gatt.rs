//! The Silhouette cutter GATT service, shared by the platform BLE backends.
//!
//! Characteristic roles are documented in the public discussion at
//! https://github.com/fablabnbg/inkscape-silhouette/issues/88 and were checked
//! against a connected Cameo 4 with a non-cutting firmware query.

pub(super) const SERVICE: &str = "e2088282-4fde-42f9-bb22-6ec3c7ed8f91";
pub(super) const WRITE: &str = "6d92661d-f429-4d67-929b-28e7a9780912";
pub(super) const INDICATE: &str = "8dcf199a-30e7-4bd4-beb6-beb57dca866c";
/// Fits the minimum BLE ATT MTU, including protocol overhead.
pub(super) const PACKET: usize = 20;
pub(super) const MAX_REPLY: usize = 65_536;
