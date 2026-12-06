//! Native Wingman UI and agent runtime, shared by the ArtCraft document editors.
#[cfg(feature = "panel")]
pub mod arguments;
#[cfg(feature = "panel")]
pub mod attachments;
#[cfg(feature = "panel")]
pub mod commands;
#[cfg(feature = "panel")]
pub mod dock;
#[cfg(feature = "panel")]
pub mod markdown;
pub use craft_wingman_hosts::bind;
pub use craft_wingman_source::host;
#[cfg(feature = "panel")]
mod wingman;
#[cfg(feature = "panel")]
pub use wingman::{
    Completion, Composer, Host, Mode, Preview, Suggestions, Tool, Wingman, assistant_parts, compact, dock_owns_focus, math_preview, mcp, mermaid,
    message_math, message_parts, pixels, provider, set_config_dir, snap,
};

/// Translation supplied by a host rendering Wingman controls in its own interface.
#[cfg(feature = "panel")]
pub trait Labels: Copy {
    fn tr(self, key: &str) -> &str;
}

/// Idempotently enable decoding of embedded image assets in the host context.
#[cfg(feature = "panel")]
pub fn install(ctx: &egui::Context) {
    egui_extras::install_image_loaders(ctx);
}

/// The approved Wingman ribbon artwork, embedded without a network or filesystem lookup.
#[cfg(feature = "panel")]
pub const ICON_BYTES: &[u8] = include_bytes!("../artcraft-ai-256.png");

/// The ribbon artwork as an egui image.
#[cfg(feature = "panel")]
pub fn icon() -> egui::ImageSource<'static> {
    egui::include_image!("../artcraft-ai-256.png")
}

#[cfg(feature = "panel")]
mod i18n {
    #[derive(Clone, Copy)]
    pub(crate) struct Language;
    impl crate::Labels for Language {
        fn tr(self, key: &str) -> &str {
            key
        }
    }
}
