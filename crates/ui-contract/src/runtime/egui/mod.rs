//! The one egui adapter: the only importer of egui's behavioural APIs.

/// The layer a widget was shown in, for a component whose own API carries one (a scalar row): egui's layer type is a
/// behavioural API (`contract/egui-import`), so it is named through here.
pub use egui::LayerId;

pub mod access;
pub mod alloc;
pub(crate) mod alt_code;
pub mod areas;
pub mod child;
pub mod clipboard;
pub(crate) mod control_click;
pub mod editor;
pub mod files;
#[cfg(feature = "testing")]
pub(crate) mod fixture;
pub mod focus;
pub mod fonts;
pub(crate) mod graceful_exit;
pub mod ime;
pub mod input;
pub mod memory;
pub mod output;
pub(crate) mod painted;
pub mod panels;
pub mod pass;
pub mod plugin;
pub mod repaint;
pub mod response;
pub(crate) mod root;
pub mod scale;
pub mod sizing;
pub mod stack;
pub mod style;
#[cfg(feature = "testing")]
pub(crate) mod surface;
pub mod text_edit;
pub(crate) mod text_fields;
pub mod text_layout;
pub mod textures;
pub mod viewports;
#[cfg(target_arch = "wasm32")]
mod web_access;
pub mod widgets;
pub(crate) mod window_fill;

pub mod injected;
pub mod input_filter;
pub mod screenshot;
