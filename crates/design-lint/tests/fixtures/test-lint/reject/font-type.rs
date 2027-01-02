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

// The type is public under its own name, and the `pub use` names its module from the root of the crate.
mod renamed {
    pub struct Writer;

    use self::Writer as Output;

    impl Output {
        pub fn write(font: &skrifa::FontRef) {} // reported
    }
}
pub use crate::renamed::Writer;

// The type is public under its other name alone.
mod exported {
    pub struct Sink;
    pub use self::Sink as Middle;
    pub use self::Middle as Target;

    impl Sink {
        pub fn write(font: &skrifa::FontRef) {} // reported
    }

    impl Target {
        pub fn close(font: &skrifa::FontRef) {} // reported
    }
}
pub use exported::Target;

// The `pub use` leads to the private module by another name.
mod aliased {
    pub struct Source;

    impl Source {
        pub fn read(font: &skrifa::FontRef) {} // reported
    }
}
use self::aliased as alias;
pub use alias::Source;

mod whole {
    pub fn all(font: &skrifa::FontRef) {} // reported
}
use self::whole as part;
pub use self::part as entire;

// The function is public under its other name alone, which is the name of a module above too.
mod api {
    pub fn read(font: &skrifa::FontRef) {} // reported
    pub use self::read as renamed;
}
pub use api::renamed;

// A glob brings in the public names of a private module, and the imports of the module around this one.
mod first {
    mod second {
        pub fn counted(font: &skrifa::FontRef) {} // reported
    }
    pub use self::second::*;
}
pub use first::counted;

// A private module covers no function of its name that a glob brings in.
mod outlines {
    pub fn traced(font: &skrifa::FontRef) {} // reported
}
mod traced {}
pub use outlines::*;

// A private function covers no module of its name either.
mod inside {
    pub mod measure {
        pub fn deep(font: &skrifa::FontRef) {} // reported
    }
}
fn measure() {}
pub use inside::*;

// A function that is imported by name covers no module that a glob brings in, and a module no function.
mod served {
    pub mod lookup {
        pub fn found(font: &skrifa::FontRef) {} // reported
    }

    pub fn scanned(font: &skrifa::FontRef) {} // reported
}
mod named {
    pub fn lookup() {}

    pub mod scanned {}
}
pub use named::{lookup, scanned};
pub use served::*;

// A struct with named fields has no constructor, and one with a private field shows it to its module alone.
mod gauges {
    pub fn record(font: &skrifa::FontRef) {} // reported

    pub fn gauge(font: &skrifa::FontRef) {} // reported
}
mod parts {
    pub struct gauge(u32);
}
struct record {}
pub use gauges::*;
pub use parts::gauge;

// A glob brings in every import that this module sees.
mod types {
    pub use skrifa::Axis;
    pub(crate) use skrifa::Charmap;
    pub(super) use skrifa::Tag;
}
pub(crate) use types::*;

pub fn on_axis(axis: Axis) {} // reported

pub fn mapped(map: Charmap) {} // reported

pub fn tagged(tag: Tag) {} // reported

// The methods of a public type are public in a block too.
const _: () = {
    impl Face<'_> {
        pub fn in_a_block(font: &FontRef) {} // reported
    }
};

struct Inner;

impl Inner {
    fn holds_an_impl(&self) {
        impl Face<'_> {
            pub fn in_a_method(font: &FontRef) {} // reported
        }
    }
}

impl Clone for Inner {
    fn clone(&self) -> Self {
        impl Face<'_> {
            pub fn in_a_method_of_a_trait(font: &FontRef) {} // reported
        }
        Self
    }
}

impl<T> Holder<T> {
    fn holds_another_impl() {
        impl Face<'_> {
            pub fn beside_the_holder(font: &FontRef) {} // reported
        }
    }

    pub fn after_the_other_impl(&self, font: &FontRef, kept: T) {} // reported
}

fn holds_an_impl() {
    impl Face<'_> {
        pub fn in_a_function(font: &FontRef) {} // reported
    }
}

// Both imports lead through the other name of the module, and one of them to a font crate.
mod origin {
    pub use skrifa::FontRef as Font;

    pub struct Local;
}
use self::origin as source;
#[cfg(windows)]
use source::Local as Either;
#[cfg(not(windows))]
use source::Font as Either;

pub fn either(font: &Either) {} // reported

pub mod around {
    use super::*;

    pub fn imported(glyph: Glyph) {} // reported

    impl Target {
        pub fn flush(font: &FontRef) {} // reported
    }
}

// A constant hides no type.
pub fn sized<const Glyph: usize>(glyph: Glyph) {} // reported

// The parameter has a name that no import has, and its bound names the import.
pub fn held<Glyphs: OutlinePen>(pen: Glyphs, glyph: Glyph) {} // reported

// The generic parameters of one type are not those of the function after it.
pub struct Holder<T>(T);

impl<Glyph> Holder<Glyph> {
    pub fn kept(&self, glyph: Glyph) {}
}

pub fn after(glyph: Glyph) {} // reported
