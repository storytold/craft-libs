//! Chapter 15: the `Overlay` data, its presets, popup handles, `OverlayUi` and the overlay host.
//!
//! One host (`host`) creates the egui layer through `runtime::egui::areas` and applies rank, backdrop, fit, scroll,
//! dismissal and the focus scope. `OverlayUi::show` and the tooltip and toast hosts run it.

/// An egui layer, as an inspected region's record names the layer its rects are in.
pub use crate::runtime::egui::areas::LayerKey;
pub use crate::runtime::egui::areas::{FloatingWindow, floating_front_to_back, layer_above_background_at, note_floating_dialog, note_floating_group};
pub use crate::runtime::overlay::{LayerRole, OpenFilter, any_open, close_popups, family, is_open, request_close, top};

pub(crate) mod container_open;
mod dismissal;
mod host;
mod hover_open;
mod opener;
mod place;
pub(crate) mod placement;
pub(crate) mod popups;
pub(crate) mod props;
mod toggles;
mod ui;

pub use crate::runtime::env::PopupRegion;
pub use container_open::{Popup, opened_from};
pub(crate) use container_open::{opener_open, retire_closed_opener, set_opener_open};
pub use host::paint_frame_layers;
pub(crate) use host::{Layer, forget_layer, host, host_window, layer_motion};
pub(crate) use opener::{LayerFloor, anchor_floor};
pub use opener::{Opener, Trigger, offer_context_menu};
pub use place::{Anchor, DragBounds, FloatPlace, OverlayFit, Place, Resize, ResizeEdges, SizeLimits, ViewportShare};
pub use placement::layer_room;
pub(crate) use placement::{fits_by_panel, measuring_room, region_for, resolve_anchor, screen_for};
pub(crate) use popups::dwell;
#[doc(hidden)]
pub use popups::popup_ended;
pub use popups::{HOLD, Overlays, PopupHandle, end_popups};
pub(crate) use popups::{apply_closes, begin_owner, note_layer_closed, open_map, popup_layer_open, popup_shown, popups_shown, write_open};
pub use props::{Dismiss, OpenerEscape, Outside, Overlay, PlacementChange, PlacementKind, UnfocusedEscape};
pub(crate) use toggles::{ToggleDecl, drive_toggles, has_toggle_nodes, shows_untoggled_popup};
pub(crate) use ui::OverlayOwner;
pub use ui::OverlayUi;

pub use hover_open::{HoverOpen, HoverOpener, HoverStep};
