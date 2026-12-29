#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

//! The fixture faces as an app's crate sees them; read by `craft-fonts-build`'s tests.

use craft_fonts_build::{EmbeddedFace, PackedFace, PackedFont, ServedFace};

/// The faces the build script embedded.
pub static CRAFT_FONTS: &[EmbeddedFace] = include!(concat!(env!("OUT_DIR"), "/craft_fonts.rs"));

/// The faces the build script wrote for serving.
pub static CRAFT_FONTS_SERVED: &[ServedFace] = include!(concat!(env!("OUT_DIR"), "/craft_fonts_served.rs"));

/// The faces the build script packed.
pub static CRAFT_FONTS_PACKED: &[PackedFace] = include!(concat!(env!("OUT_DIR"), "/craft_fonts_packed.rs"));

/// A packed table without faces, in a module whose imports only the table uses.
pub mod packed_none {
    use craft_fonts_build::{PackedFace, PackedFont};

    /// A packed table whose filter kept no face.
    pub static CRAFT_FONTS: &[PackedFace] = include!(concat!(env!("OUT_DIR"), "/craft_fonts_packed_none.rs"));
}

/// The font file the build script packed by itself.
pub static OWN_FONT: PackedFont = include!(concat!(env!("OUT_DIR"), "/own_font.rs"));
