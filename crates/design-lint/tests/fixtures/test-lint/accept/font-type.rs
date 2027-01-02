// Functions that keep the types of a font crate to themselves, or that are not public.

use craft_ui::fonts::FontRef;
use skrifa::{GlyphId, outline::OutlinePen};

pub struct Face(Vec<u8>);

struct Reader<'a>(skrifa::FontRef<'a>);

impl Face {
    // The name is the one of another crate's type.
    pub fn named(font: FontRef) -> Self {
        Self(Vec::new())
    }

    pub fn glyph(&self, ch: char) -> Option<u32> {
        let font = skrifa::FontRef::new(&self.0).ok()?;
        let glyph: GlyphId = find(&font, ch)?;
        Some(glyph.to_u32())
    }

    pub(crate) fn glyph_id(&self, ch: char) -> Option<GlyphId> {
        None
    }

    fn font(&self) -> skrifa::FontRef<'_> {
        todo!()
    }
}

impl<'a> Reader<'a> {
    pub fn new(font: skrifa::FontRef<'a>) -> Self {
        Self(font)
    }
}

// The signature is the one of the trait.
impl From<GlyphId> for Face {
    fn from(glyph: GlyphId) -> Self {
        Self(Vec::new())
    }
}

mod inner {
    pub fn glyph() -> skrifa::GlyphId {
        skrifa::GlyphId::NOTDEF
    }
}

// The module names one of its functions, and the other one stays in it.
mod picked {
    pub fn count() -> usize {
        0
    }

    pub fn glyph() -> skrifa::GlyphId {
        skrifa::GlyphId::NOTDEF
    }
}
pub use picked::count;
use picked::glyph;

// Two imports that lead to each other.
pub mod sides {
    use left::right;
    use right::left;

    pub fn joined(side: left::Side) {}
}

// An import of this module is not one of the module in it.
pub mod other {
    pub fn named(glyph: GlyphId) {}
}

// Other names and other modules lead to the private type.
use self::Reader as Private;

impl<'a> Private<'a> {
    pub fn renamed(font: skrifa::FontRef<'a>) {}
}

pub mod beside {
    use super::Private as Hidden;

    impl<'a> Hidden<'a> {
        pub fn renamed_again(font: skrifa::FontRef<'a>) {}
    }

    impl<'a> super::Reader<'a> {
        pub fn by_path(font: skrifa::FontRef<'a>) {}
    }
}

// The type stays in its private module, and so does the module with the functions, apart from one of them.
mod hidden {
    pub struct Table;
}

mod partly {
    pub fn shown() {}

    impl super::hidden::Table {
        pub fn read(font: &skrifa::FontRef) {}
    }
}
pub use partly::shown;

// The other names of a module and of its function stay in the file too.
mod spare {
    pub fn read(font: &skrifa::FontRef) {}
    pub use self::read as renamed;

    pub fn count() -> usize {
        0
    }
}
use self::spare as second;
pub use second::count;

// A glob that is not `pub` shows nothing, and the one of another module does not bring in its imports.
mod listed {
    use skrifa::MetadataProvider;

    pub fn all(font: &skrifa::FontRef) {}
}
pub mod beside_it {
    use super::listed::*;

    pub fn provided(provider: &impl MetadataProvider) {}
}

// The root has a function of its own in place of the one that the glob would bring in.
mod covered {
    pub fn measured(font: &skrifa::FontRef) {}
}
pub use covered::*;
pub fn measured() {}

// The caller gets bytes, whose number comes from a type of the font crate.
pub fn bytes() -> [u8; size_of::<skrifa::GlyphId>()] {
    todo!()
}

// A constructor, a constant and an imported function cover a function too.
mod built {
    pub fn tuple(font: &skrifa::FontRef) {}
    pub fn unit(font: &skrifa::FontRef) {}
    pub fn constant(font: &skrifa::FontRef) {}
    pub fn fixed(font: &skrifa::FontRef) {}
    pub fn dial(font: &skrifa::FontRef) {}
    pub fn probed(font: &skrifa::FontRef) {}
}
mod plain {
    pub struct dial(pub u32);
    pub fn probed() {}
}
pub use built::*;
pub use plain::{dial, probed};
struct tuple(u32);
struct unit;
const constant: u32 = 0;
static fixed: u32 = 0;

// What a module shows to the module around it alone does not get further, and neither does what it only sees itself.
mod narrow {
    use skrifa::Charmap;

    pub mod deep {
        pub(super) use skrifa::Tag;
        pub(in crate::narrow) use skrifa::Axis;
        pub use super::*;
    }
}
use narrow::deep::*;

pub fn narrowed(tag: Tag, axis: Axis, map: Charmap) {}

// Code outside a block can not name what the block declares, and a type of the block hides an import of its name.
fn with_items() {
    pub fn inside(font: &skrifa::FontRef) {}

    struct Inside;

    impl Inside {
        pub fn read(font: &skrifa::FontRef) {}
    }
}

const _: () = {
    pub fn local(font: &skrifa::FontRef) {}

    pub trait Local {
        fn read(font: &skrifa::FontRef);
    }

    pub struct GlyphId;

    impl GlyphId {
        pub fn of(font: &skrifa::FontRef) {}
    }

    impl Face {
        pub fn of_a_block(glyph: GlyphId) {}
    }
};

// Two globs that lead to each other.
pub mod left_side {
    pub use super::right_side::*;
}
pub mod right_side {
    pub use super::left_side::*;

    pub fn joined(side: Side) {}
}

// A generic parameter hides the import of its name.
pub fn drawn<OutlinePen>(pen: OutlinePen) {}

pub struct Holder<T>(T);

impl<GlyphId> Holder<GlyphId> {
    pub fn glyph(&self) -> &GlyphId {
        &self.0
    }
}

pub trait Wraps<GlyphId> {
    fn wrap(glyph: GlyphId) -> Self;
}

#[cfg(test)]
mod tests {
    pub fn font() -> skrifa::FontRef<'static> {
        todo!()
    }
}
