//! Reading a font's nominal character to glyph mapping.

use skrifa::charmap::{Charmap, Mappings};
use skrifa::raw::TableProvider;
use skrifa::raw::tables::cmap::CmapSubtable;
use skrifa::raw::tables::name::MacRomanMapping;
use skrifa::{FontRef, GlyphId, MetadataProvider};

/// A font's nominal mapping from Unicode characters to glyphs.
///
/// This is [`Charmap`], which reads Unicode and symbol tables, plus the Mac Roman table
/// (platform 1, encoding 0) of a font that has no other table a text shaper would use. Older Mac
/// fonts have only that table, usually in format 0 or 6. Its codes are converted, so both
/// [`map`](Self::map) and [`mappings`](Self::mappings) speak Unicode. The other Macintosh
/// encodings, such as Japanese, are not read.
#[derive(Clone)]
pub struct CharacterMap<'a> {
    unicode: Charmap<'a>,
    /// Set only when `unicode` has no map.
    mac_roman: Option<CmapSubtable<'a>>,
}

impl<'a> CharacterMap<'a> {
    /// Reads the mapping of `font`. A font without a usable table gives an empty map.
    pub fn new(font: &FontRef<'a>) -> Self {
        let unicode = font.charmap();
        let mac_roman = if unicode.has_map() { None } else { mac_roman_subtable(font) };
        Self { unicode, mac_roman }
    }

    /// Whether the font has a table this type reads.
    pub fn has_map(&self) -> bool {
        self.unicode.has_map() || self.mac_roman.is_some()
    }

    /// Whether the table is a symbol table, whose codes are not Unicode characters.
    pub fn is_symbol(&self) -> bool {
        self.unicode.is_symbol()
    }

    /// The nominal glyph of `ch`; `None` when the font does not map it or maps it to `.notdef`.
    pub fn map(&self, ch: impl Into<u32>) -> Option<GlyphId> {
        let ch = ch.into();
        match &self.mac_roman {
            Some(table) => mapped(table, MacRomanMapping.encode(char::from_u32(ch)?)?),
            None => self.unicode.map(ch),
        }
    }

    /// The mapped code points and their glyphs, without those mapped to `.notdef`. A Unicode or
    /// symbol table is listed by [`Charmap::mappings`], whose limits leave out U+10FFFF. A Mac Roman
    /// table's characters come in code point order. Mac Roman has one byte per code, so an entry
    /// for a code above 255 is no character and is not listed.
    pub fn mappings(&self) -> CharacterMappings<'a> {
        CharacterMappings(match &self.mac_roman {
            Some(table) => {
                let mut pairs: Vec<(u32, GlyphId)> =
                    (0..=u8::MAX).filter_map(|code| Some((u32::from(MacRomanMapping.decode(code)), mapped(table, code)?))).collect();
                pairs.sort_unstable_by_key(|&(ch, _)| ch);
                Inner::MacRoman(pairs.into_iter())
            }
            None => Inner::Unicode(self.unicode.mappings()),
        })
    }
}

/// The font's Mac Roman table, when that is the table a shaper picks. A font can also have a
/// Unicode table that [`Charmap`] does not read. In format 0, 6 or 10, shapers use that table, so
/// the Mac Roman table is left alone. In format 2 or 8, shapers skip it and use Mac Roman.
fn mac_roman_subtable<'a>(font: &FontRef<'a>) -> Option<CmapSubtable<'a>> {
    let (_, record, table) = font.cmap().ok()?.best_subtable()?;
    record.is_mac_roman().then_some(table)
}

fn mapped(table: &CmapSubtable<'_>, code: u8) -> Option<GlyphId> {
    table.map_codepoint(code).filter(|&glyph| glyph != GlyphId::NOTDEF)
}

/// Iterator over the code points a font maps and their glyphs, from [`CharacterMap::mappings`].
#[derive(Clone)]
pub struct CharacterMappings<'a>(Inner<'a>);

#[derive(Clone)]
enum Inner<'a> {
    Unicode(Mappings<'a>),
    MacRoman(std::vec::IntoIter<(u32, GlyphId)>),
}

impl Iterator for CharacterMappings<'_> {
    type Item = (u32, GlyphId);

    fn next(&mut self) -> Option<Self::Item> {
        match &mut self.0 {
            Inner::Unicode(mappings) => mappings.next(),
            Inner::MacRoman(pairs) => pairs.next(),
        }
    }
}
