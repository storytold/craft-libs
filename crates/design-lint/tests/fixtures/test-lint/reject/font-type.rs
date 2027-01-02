// Public functions whose signature names a type of a font crate.

use harfrust::{self as shaper, Feature};
use skrifa::{FontRef, GlyphId as Glyph, outline::OutlinePen, raw};
use raw::tables::cmap::Cmap;

pub struct Face<'a>(FontRef<'a>);

impl<'a> Face<'a> {
    pub fn new(font: FontRef<'a>) -> Self { // reported
        Self(font)
    }

    pub fn glyph(&self, ch: char) -> Option<Glyph> { // reported
        None
    }

    pub fn draw(&self, pen: &mut impl OutlinePen) {} // reported
}

pub fn map(table: &Cmap<'_>) {} // reported

pub fn shape(features: &[Feature], font: &shaper::Font) {} // reported

pub fn collection() -> ::fontique::Collection { // reported
    todo!()
}

pub fn bounded<P>(pen: P) where P: OutlinePen {} // reported

pub trait Draw {
    fn outline(&self, glyph: Glyph); // reported
}

// The name is a type of a font crate on one system alone.
#[cfg(windows)]
use skrifa::MetadataProvider as Provider;
#[cfg(not(windows))]
use crate::Provider;

pub fn provided(provider: &impl Provider) {} // reported

// Code outside can name what a `pub use` takes from a private module.
mod shown {
    pub fn glyph() -> skrifa::GlyphId { // reported
        skrifa::GlyphId::NOTDEF
    }

    pub struct Reader;

    impl Reader {
        pub fn read(font: &skrifa::FontRef) {} // reported
    }

    pub mod inner {
        pub fn all() -> skrifa::GlyphId { // reported
            skrifa::GlyphId::NOTDEF
        }
    }
}
pub use self::shown::{Reader as FontReader, glyph, inner::*};

pub mod child {
    use super::FontRef as Font;

    pub fn imported(font: &Font) {} // reported

    pub fn by_path(font: &super::FontRef) {} // reported
}

pub mod tables {
    use write_fonts::tables::name::Name;

    pub fn name() -> Name { // reported
        Name::default()
    }
}
