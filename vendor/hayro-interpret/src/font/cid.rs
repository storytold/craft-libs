use crate::font::blob::{CffFontBlob, OpenTypeFontBlob, Type1FontBlob};
use crate::font::generated::glyph_names;
use crate::font::facts::{DictFacts, FontFacts, FontKind, GlyphFacts};
use crate::font::standard_font::{COMPOSITE_GLYPH_BASE, composed_outline, composite_id, select_standard_font};
use crate::font::{
    FallbackFontQuery, FontFlags, FontQuery, read_to_unicode, stretch_glyph, strip_subset_prefix,
};
use crate::{CMapResolverFn, CacheKey, FontResolverFn};
use hayro_cmap::{BfString, CMap, CharacterCollection, CidFamily, WritingMode};
use hayro_syntax::object;
use hayro_syntax::object::Dict;
use hayro_syntax::object::Name;
use hayro_syntax::object::Stream;
use hayro_syntax::object::dict::keys::*;
use hayro_syntax::object::{Array, Object, ObjectIdentifier};
use kurbo::{BezPath, Vec2};
use skrifa::attribute::Style;
use skrifa::charmap::MapVariant;
use skrifa::raw::TableProvider;
use skrifa::raw::collections::int_set::Domain;
use skrifa::raw::tables::gsub::{ExtensionSubtable, Gsub, SingleSubst, SubstitutionLookup};
use skrifa::raw::tables::post::DEFAULT_GLYPH_NAMES;
use skrifa::raw::types::Tag;
use skrifa::{FontRef, GlyphId, MetadataProvider};
use std::collections::HashMap;
use std::ops::Deref;
use std::sync::Arc;
use std::sync::OnceLock;

#[derive(Debug)]
pub(crate) struct Type0Font {
    font_type: FontType,
    horizontal: bool,
    cache_key: u128,
    dw: f32,
    dw2: (f32, f32),
    widths: HashMap<u32, f32>,
    encoding: CMap,
    to_unicode: Option<CMap>,
    widths2: HashMap<u32, [f32; 3]>,
    cid_to_gid_map: CidToGIdMap,
    /// PostScript name from the PDF.
    postscript_name: Option<String>,
    /// Font flags from the font descriptor.
    font_flags: Option<FontFlags>,
    /// Whether this font is using a fallback (non-embedded) font.
    fallback: bool,
    /// Whether the `to_unicode` map is a UCS2 `CMap` (CID-indexed) rather than
    /// a `ToUnicode` `CMap` (code-indexed).
    to_unicode_is_cid_indexed: bool,
    /// PdfCraft patch (84): the character collection's UCS2 CMap (by CID), for the codes the
    /// font's own `/ToUnicode` gives nothing for, whether or not its program is embedded.
    ucs2: Option<Ucs2>,
    /// PdfCraft patch: whether the CIDs belong to an Adobe character collection (Japan1, GB1,
    /// CNS1, Korea1), whose glyph numbering no substitute other than a CID-keyed CFF font shares.
    adobe_collection: bool,
    /// PdfCraft patch (107): for a substitute of a font of an Adobe collection, which CIDs are
    /// the vertical forms of their characters, drawn with the substitute's vertical glyphs.
    vertical_forms: Option<VerticalForms>,
    /// PdfCraft patch: `/ToUnicode /Identity-H` (a name, not a CMap stream), which CAD exporters
    /// such as WSCAD write for fonts whose two-byte codes are UTF-16 code units. Acrobat shows
    /// such text as the code's Unicode value; the identity CMap the name resolves to maps codes
    /// to CIDs only and gave no text at all.
    identity_to_unicode: bool,
    /// PdfCraft patch: an Arial or a Times New Roman the PDF doesn't embed, as a TrueType CID
    /// font (`CIDFontType2`) whose CIDs aren't of an Adobe character collection. Its CIDToGIDMap
    /// gives glyph indexes in the author's font, which numbers its first 258 glyphs in the
    /// standard Macintosh order of the TrueType `post` table (#5889, #6449).
    mac_glyph_order: bool,
    /// PdfCraft patch (107): what the font's facts read from its dictionary.
    dict_facts: DictFacts,
    /// Whether a non-embedded stand-in chosen from the font name or descriptor is italic/oblique.
    substitute_italic: bool,
    /// PdfCraft patch (107): whether the embedded CID-keyed CFF program's charset gives glyph
    /// `n` CID `n`, so its CIDs are glyph ids; worked out once, on the first facts asked for.
    cff_cids_are_glyph_ids: OnceLock<bool>,
    /// PdfCraft patch (107): whether `/Encoding` names the predefined `Identity-H` or
    /// `Identity-V` CMap. An embedded CMap may call itself either and still map codes to other
    /// CIDs, so its own name says nothing.
    identity_encoding: bool,
}

impl Type0Font {
    /// Reads a Type 0 font from its dictionary: the descendant CID font, the encoding CMap and
    /// the code-to-Unicode map (`/ToUnicode`, the `/Identity-H` name, or the UCS2 CMap).
    pub(crate) fn new(
        dict: &Dict<'_>,
        font_resolver: &FontResolverFn,
        cmap_resolver: &CMapResolverFn,
    ) -> Option<Self> {
        let cmap = read_encoding(&dict.get::<Object<'_>>(ENCODING)?, cmap_resolver)?;
        let identity_encoding = names_identity_cmap(dict);

        let horizontal = cmap.metadata().writing_mode != Some(WritingMode::Vertical);

        let descendant_font = dict
            .get::<Array<'_>>(DESCENDANT_FONTS)?
            .iter::<Dict<'_>>()
            .next()?;
        let font_descriptor = descendant_font
            .get::<Dict<'_>>(FONT_DESC)
            .unwrap_or_default();

        let character_collection = cmap
            .metadata()
            .character_collection
            .clone()
            .filter(|cc| cc.family != CidFamily::AdobeIdentity)
            .or_else(|| read_cid_system_info(&descendant_font));

        let (font_type, fallback, substitute_italic) = match FontType::new(&font_descriptor) {
            Some(ft) => (ft, false, false),
            None => {
                let (query, substitute_italic) =
                    if let Some((standard, _)) = select_standard_font(dict, &font_descriptor) {
                        (FontQuery::Standard(standard), standard.is_italic())
                    } else {
                        // PdfCraft patch: the style comes from the descendant's descriptor.
                        let mut query =
                            FallbackFontQuery::with_descriptor(dict, Some(font_descriptor.clone()));
                        query.character_collection = character_collection.clone();
                        let is_italic = query.is_italic;

                        warn!(
                            "unable to load CID font {} ({:?}), attempting fallback",
                            query.post_script_name.as_deref().unwrap_or("(no name)"),
                            dict.obj_id()
                        );

                        (FontQuery::Fallback(query), is_italic)
                    };

                let (data, index) = font_resolver(&query)?;
                let blob = OpenTypeFontBlob::new(data.clone(), index)
                    .map(FontType::OpenType)
                    .or_else(|| CffFontBlob::new(data).map(FontType::Cff))?;
                (blob, true, substitute_italic)
            }
        };

        let default_width = descendant_font.get::<f32>(DW).unwrap_or(1000.0);
        let dw2 = descendant_font
            .get::<[f32; 2]>(DW2)
            .map(|v| (v[0], v[1]))
            .unwrap_or((880.0, -1000.0));

        let widths = descendant_font
            .get::<Array<'_>>(W)
            .and_then(|a| read_widths(&a))
            .unwrap_or_default();
        let widths2 = descendant_font
            .get::<Array<'_>>(W2)
            .and_then(|a| read_widths2(&a))
            .unwrap_or_default();
        let cid_to_gid_map = CidToGIdMap::new(&descendant_font).unwrap_or_default();
        let cache_key = dict.cache_key();

        let mut to_unicode = read_to_unicode(dict, cmap_resolver);
        let identity_to_unicode = dict
            .get::<Name<'_>>(TO_UNICODE)
            .is_some_and(|n| matches!(n.as_ref(), b"Identity-H" | b"Identity-V"));
        let mut to_unicode_is_cid_indexed = false;

        // PdfCraft patch (84): the character collection's UCS2 CMap (ISO 32000-2 §9.10.2), CID
        // to Unicode, for a font of an Adobe collection whether or not its program is embedded.
        let mut ucs2 = character_collection
            .as_ref()
            .and_then(|cc| cc.family.ucs2_cmap())
            .and_then(|name| (cmap_resolver)(name))
            .map(|data| Ucs2 {
                data,
                resolver: cmap_resolver.clone(),
                map: OnceLock::new(),
            });
        // If there is no ToUnicode map, try to get the UCS2 CMap.
        if fallback
            && to_unicode.is_none()
            && let Some(ucs2_cmap) = ucs2.take().and_then(|u| u.parse())
        {
            to_unicode = Some(ucs2_cmap);
            to_unicode_is_cid_indexed = true;
        }

        let adobe_collection = character_collection
            .as_ref()
            .is_some_and(|cc| cc.family.ucs2_cmap().is_some());
        // PdfCraft patch (107): only a substitute draws a CID through its character, and so
        // loses the vertical form the CID names; an embedded program has the CID's own glyph.
        let vertical_forms = character_collection
            .as_ref()
            .filter(|_| fallback)
            .and_then(|cc| VerticalForms::new(&cc.family, cmap_resolver));

        let postscript_name = dict
            .get::<Name<'_>>(BASE_FONT)
            .map(|n| strip_subset_prefix(n.as_str()).to_string());

        // PdfCraft patch: the descendant names the font program itself; a Type 0 font's own
        // `/BaseFont` may carry the CMap's name after it.
        let mac_glyph_order = fallback
            && !adobe_collection
            && descendant_font
                .get::<Name<'_>>(SUBTYPE)
                .is_some_and(|s| s.deref() == CID_FONT_TYPE2)
            && descendant_font
                .get::<Name<'_>>(BASE_FONT)
                .is_some_and(|n| numbers_glyphs_in_mac_order(strip_subset_prefix(n.as_str())));

        // Extract font flags from descriptor
        let font_flags = font_descriptor
            .get::<u32>(FLAGS)
            .and_then(FontFlags::from_bits);

        let dict_facts = DictFacts::new(dict, Some(&descendant_font));

        Some(Self {
            cache_key,
            horizontal,
            encoding: cmap,
            to_unicode,
            font_type,
            dw: default_width,
            dw2,
            widths,
            widths2,
            cid_to_gid_map,
            postscript_name,
            font_flags,
            fallback,
            to_unicode_is_cid_indexed,
            ucs2,
            adobe_collection,
            vertical_forms,
            identity_to_unicode,
            mac_glyph_order,
            dict_facts,
            substitute_italic,
            cff_cids_are_glyph_ids: OnceLock::new(),
            identity_encoding,
        })
    }

    pub(crate) fn map_code(&self, code: u32) -> GlyphId {
        let Some(cid) = self.code_to_cid(code) else {
            return GlyphId::NOTDEF;
        };

        // UCS2 maps are indexed by CIDs, while embededd `ToUnicode` maps are
        // indexed by character code.
        let to_unicode_key = if self.to_unicode_is_cid_indexed {
            cid
        } else {
            code
        };

        if self.fallback
            && let Some(glyph) = self.map_via_unicode(to_unicode_key, cid)
        {
            // Yay, Unicode worked!
            return glyph;
        }

        // PdfCraft patch: the CID of an Arial or a Times New Roman the PDF doesn't embed names
        // one of that font's glyphs, which the substitute draws by that name. Taken as the
        // substitute's own glyph index it drew an unrelated glyph: "Low Power" as
        // "@ck 'Dck Yf" (#5889), "Salarié(e) du régime" as "Salari²*g+f w't²i lo" (#6449).
        if self.mac_glyph_order
            && let Some(glyph) = self.map_via_mac_glyph_name(cid)
        {
            return glyph;
        }

        // PdfCraft patch: a substitute that isn't CID-keyed numbers its glyphs its own way, so
        // the CID of an Adobe character collection taken as its glyph index draws an unrelated
        // glyph. Draw .notdef, as for a CID the font has no glyph for.
        if self.fallback
            && self.adobe_collection
            && !matches!(&self.font_type, FontType::Cff(c) if c.is_cid())
        {
            return GlyphId::NOTDEF;
        }

        // At this point, not much we can do anymore. Just hope that the
        // selected font has the right glyph order, and map via that.

        match &self.font_type {
            FontType::OpenType(_) => self.cid_to_gid_map.map(cid as u16),
            FontType::Cff(c) => {
                if c.is_cid() {
                    // Very confusing stuff going on here, see https://github.com/mozilla/pdf.js/pull/15563.
                    // The PDF spec makes it sounds like cid-to-gid map should only be used for TrueType fonts,
                    // but Acrobat also seems to support it for CFF fonts with some weird behavior.
                    if matches!(self.cid_to_gid_map, CidToGIdMap::Identity) {
                        c.glyph_index_by_cid(cid as u16).unwrap_or(GlyphId::NOTDEF)
                    } else {
                        GlyphId::new(self.cid_to_gid_map.inverse_map(GlyphId::new(cid)) as u32)
                    }
                } else {
                    self.cid_to_gid_map.map(cid as u16)
                }
            }
            // Maybe we need similar processing to CFF fonts? But since
            // Type1 fonts are invalid anyway, let's just ignore for now.
            FontType::Type1(_) => GlyphId::new(cid),
        }
    }

    /// Map a character code (or CID) to a glyph ID
    /// by first getting its Unicode and then looking up the codepoint in the
    /// font's cmap. `cid` is the code's CID.
    fn map_via_unicode(&self, key: u32, cid: u32) -> Option<GlyphId> {
        let to_unicode = self.to_unicode.as_ref()?;

        let (character, selector) = to_unicode
            .lookup_bf_string(key)
            .or_else(|| {
                for len in 0..4 {
                    if let Some(code) = to_unicode.lookup_cid_code(key, len)
                        && let Some(code) = char::from_u32(code.to_u32())
                    {
                        return Some(BfString::Char(code));
                    }
                }

                None
            })
            .and_then(|bf| match bf {
                BfString::Char(c) => Some((c, None)),
                // PdfCraft patch: a character and a variation selector is that character in a
                // given form, as Adobe-Japan1 maps the JIS X 0208 forms of the kanji that
                // JIS X 0213:2004 redrew (噂 is U+5642 U+E0100). Other strings (ligatures) still
                // have no glyph.
                BfString::String(s) => {
                    let mut chars = s.chars();
                    let character = chars.next()?;
                    let selector = chars.next().filter(|c| is_variation_selector(*c))?;
                    chars.next().is_none().then_some((character, Some(selector)))
                }
            })?;

        match &self.font_type {
            FontType::OpenType(t) => {
                let font = t.font_ref();
                let charmap = font.charmap();
                // PdfCraft patch: the face's glyph for that form when its `cmap` has one, else its
                // glyph for the character, as when a form isn't supported (Unicode FAQ on
                // variation sequences).
                let glyph = if let Some(selector) = selector
                    && let Some(MapVariant::Variant(glyph)) = charmap.map_variant(character, selector)
                {
                    Some(glyph)
                } else {
                    // PdfCraft patch: a substitute may lack a spacing character (#3601; e.g.
                    // Adobe-Japan1's U+2002). Draw its ordinary space instead of .notdef;
                    // the PDF's widths and Unicode mapping still determine advance and text.
                    charmap.map(character).or_else(|| match character {
                        '\u{00a0}' | '\u{2000}'..='\u{200a}' | '\u{202f}' | '\u{205f}' | '\u{3000}' => charmap.map(' '),
                        _ => None,
                    })
                }?;
                // PdfCraft patch (107): a CID that is its character's vertical form (「 in a
                // vertical column is CID 7911 in Adobe-Japan1, not 686) draws the substitute's
                // vertical glyph for the character, not its ordinary one (#7167).
                Some(match &self.vertical_forms {
                    Some(forms) if forms.is_vertical_form(cid, character) => {
                        forms.vertical_glyph(font, glyph)
                    }
                    _ => glyph,
                })
            }
            FontType::Cff(c) => {
                // Map codepoint to glyph name via AFL, and then look it up.
                let by_name = |character: char| {
                    glyph_names::get_reverse(character).and_then(|name| c.glyph_index_by_name(name))
                };
                // PdfCraft patch: a soft hyphen the substitute has no glyph for is its hyphen
                // (#5888). Windows exporters map the hyphen glyph of a font they don't embed to
                // U+00AD, which ISO 32000-2 Annex D.2 calls typographically the same as the
                // hyphen; without this the CID, taken as a glyph index, drew an unrelated glyph.
                by_name(character).or_else(|| (character == '\u{00ad}').then(|| by_name('-')).flatten())
                    .or_else(|| {
                        // An explicit Latin scalar in an unembedded Arial/Times CID font can
                        // name a letter missing from the substitute (PdfCraft #8924).
                        if !self.mac_glyph_order || c.is_cid() || selector.is_some() {
                            return None;
                        }
                        composite_id(u32::from(character), glyph_names::get_reverse(character)?, |name| c.glyph_index_by_name(name))
                    })
            }
            FontType::Type1(_) => {
                // We could in theory map to a glyph via AFL and then look up
                // the glyph index in the encoding, but since skrifa doesn't have
                // an API for that and this is only really necessary for fallback
                // fonts (which currently only supports OpenType and CFF as fallback),
                // so we don't support this for now.
                None
            }
        }
    }

    /// PdfCraft patch: the substitute's glyph for the author's glyph that `cid` gives, found by
    /// that glyph's name in the standard Macintosh order. `None` past the 258 glyphs the order
    /// names, and for a substitute that isn't a name-keyed CFF font (the standard substitutes
    /// are); .notdef for a name the substitute has no glyph for.
    fn map_via_mac_glyph_name(&self, cid: u32) -> Option<GlyphId> {
        let FontType::Cff(c) = &self.font_type else {
            return None;
        };
        if c.is_cid() {
            return None;
        }
        let gid = self.cid_to_gid_map.map(u16::try_from(cid).ok()?);
        let name = *DEFAULT_GLYPH_NAMES.get(usize::try_from(gid.to_u32()).ok()?)?;
        // `.null` and `nonmarkingreturn` draw nothing, and `nonbreakingspace` is a space.
        let name = match name {
            ".null" | "nonmarkingreturn" | "nonbreakingspace" => "space",
            name => name,
        };
        Some(c.glyph_index_by_name(name).unwrap_or(GlyphId::NOTDEF))
    }

    fn code_to_cid(&self, code: u32) -> Option<u32> {
        for byte_len in 1..=4_u8 {
            if let Some(cid) = self.encoding.lookup_cid_code(code, byte_len) {
                return Some(cid);
            }
        }

        None
    }

    pub(crate) fn outline_glyph(&self, glyph: GlyphId, code: u32) -> BezPath {
        let path = match &self.font_type {
            FontType::OpenType(t) => t.outline_glyph(glyph),
            FontType::Cff(c) => {
                let italic = if self.fallback {
                    self.substitute_italic
                } else {
                    self.is_italic()
                };
                if let Some(character) = glyph.to_u32().checked_sub(COMPOSITE_GLYPH_BASE).and_then(char::from_u32)
                    && let Some(name) = glyph_names::get_reverse(character)
                    && let Some(path) = composed_outline(name, italic, |part| {
                        c.glyph_index_by_name(part).map(|g| c.outline_glyph(g))
                    })
                {
                    return path;
                }
                c.outline_glyph(glyph)
            }
            FontType::Type1(t) => t.outline_glyph(glyph),
        };

        if self.fallback
            && let FontType::OpenType(t) = &self.font_type
            && let Some(cid) = self.code_to_cid(code)
            && let Some(actual_width) = t.glyph_metrics().advance_width(glyph)
            // Only use an expected width if there is an explicit /W array,
            // not the default width, as it leads to weird results from my testing.
            && let Some(expected_width) = self.widths.get(&cid).copied()
        {
            return stretch_glyph(path, expected_width, actual_width);
        }

        path
    }

    pub(crate) fn font_data(&self) -> Option<crate::font::FontData> {
        match &self.font_type {
            FontType::OpenType(t) => Some(t.font_data()),
            FontType::Cff(c) => Some(c.font_data()),
            FontType::Type1(_) => None,
        }
    }

    /// Craft patch (flatten): the face index of `font_data`.
    pub(crate) fn font_index(&self) -> u32 {
        match &self.font_type {
            FontType::OpenType(t) => t.index(),
            FontType::Cff(_) | FontType::Type1(_) => 0,
        }
    }

    /// Craft patch (flatten): whether `font_data` comes from the file rather than the font
    /// resolver.
    pub(crate) fn is_embedded(&self) -> bool {
        !self.fallback
    }

    /// Get the PostScript name.
    pub(crate) fn postscript_name(&self) -> Option<&str> {
        self.postscript_name.as_deref()
    }

    /// Get the font weight (100-900, 400=normal, 700=bold).
    ///
    /// Returns `None` if weight cannot be determined (CFF fonts or invalid weight).
    pub(crate) fn weight(&self) -> Option<u32> {
        match &self.font_type {
            FontType::OpenType(t) => {
                let weight = t.font_ref().attributes().weight.value().round() as u32;
                if weight > 0 { Some(weight) } else { None }
            }
            FontType::Cff(_) | FontType::Type1(_) => None,
        }
    }

    /// Check if font is italic based on font flags or font attributes.
    pub(crate) fn is_italic(&self) -> bool {
        if let Some(flags) = &self.font_flags
            && flags.contains(FontFlags::ITALIC)
        {
            return true;
        }
        match &self.font_type {
            FontType::OpenType(t) => t.font_ref().attributes().style != Style::Normal,
            FontType::Cff(_) | FontType::Type1(_) => self.substitute_italic,
        }
    }

    /// Check if font is serif based on font flags.
    pub(crate) fn is_serif(&self) -> bool {
        self.font_flags
            .as_ref()
            .is_some_and(|f| f.contains(FontFlags::SERIF))
    }

    /// Check if font is monospace based on font flags or font metrics.
    pub(crate) fn is_monospace(&self) -> bool {
        if let Some(flags) = &self.font_flags
            && flags.contains(FontFlags::FIXED_PITCH)
        {
            return true;
        }
        match &self.font_type {
            FontType::OpenType(t) => {
                t.font_ref()
                    .metrics(
                        skrifa::instance::Size::unscaled(),
                        skrifa::instance::LocationRef::default(),
                    )
                    .is_monospace
            }
            FontType::Cff(_) | FontType::Type1(_) => false,
        }
    }

    pub(crate) fn code_advance(&self, code: u32) -> Vec2 {
        let cid = self.code_to_cid(code).unwrap_or(0);
        if self.horizontal {
            Vec2::new(self.horizontal_width(cid) as f64, 0.0)
        } else if let Some([w, _, _]) = self.widths2.get(&cid) {
            Vec2::new(0.0, *w as f64)
        } else {
            Vec2::new(0.0, self.dw2.1 as f64)
        }
    }

    /// PdfCraft patch: the code's width w0 (its horizontal displacement, from `/W` or `/DW`)
    /// in either writing mode. In vertical writing it is the glyph's extent across the column
    /// (ISO 32000-2 §9.7.4.3).
    pub(crate) fn code_horizontal_width(&self, code: u32) -> f32 {
        self.horizontal_width(self.code_to_cid(code).unwrap_or(0))
    }

    fn horizontal_width(&self, cid: u32) -> f32 {
        self.widths.get(&cid).copied().unwrap_or(self.dw)
    }

    pub(crate) fn is_horizontal(&self) -> bool {
        self.horizontal
    }

    pub(crate) fn read_code(&self, bytes: &[u8], offset: usize) -> (u32, usize) {
        let mut code = 0_u32;
        let remaining = bytes.len() - offset;

        for n in 0..4.min(remaining) {
            code = (code << 8) | bytes[offset + n] as u32;

            if self.encoding.lookup_cid_code(code, (n + 1) as u8).is_some() {
                return (code, n + 1);
            }
        }

        (0, 1)
    }

    pub(crate) fn origin_displacement(&self, code: u32) -> Vec2 {
        let cid = self.code_to_cid(code).unwrap_or(0);

        if self.is_horizontal() {
            Vec2::default()
        } else if let Some([_, v1, v2]) = self.widths2.get(&cid) {
            Vec2::new(-*v1 as f64, -*v2 as f64)
        } else {
            Vec2::new(-self.horizontal_width(cid) as f64 / 2.0, -self.dw2.0 as f64)
        }
    }

    /// PdfCraft patch (107): what the font's facts read from its dictionary.
    pub(crate) fn dict_facts(&self) -> &DictFacts {
        &self.dict_facts
    }

    /// PdfCraft patch (107): whether codes are CIDs and CIDs glyph ids: an `Identity-H` or
    /// `Identity-V` encoding CMap and an identity `/CIDToGIDMap`.
    fn identity_codes(&self) -> bool {
        matches!(self.cid_to_gid_map, CidToGIdMap::Identity) && self.identity_encoding()
    }

    /// PdfCraft patch (107): whether the encoding CMap is the predefined `Identity-H` or
    /// `Identity-V` (codes are CIDs), whatever the `/CIDToGIDMap`.
    pub(crate) fn identity_encoding(&self) -> bool {
        self.identity_encoding
    }

    /// PdfCraft patch (107): how many glyphs the embedded program has (`maxp` of a TrueType or
    /// OpenType program, the charstrings of a CFF one); `None` for a substitute.
    pub(crate) fn program_glyphs(&self) -> Option<u32> {
        if self.fallback {
            return None;
        }
        match &self.font_type {
            FontType::OpenType(t) => {
                use skrifa::raw::TableProvider;
                t.font_ref()
                    .maxp()
                    .ok()
                    .map(|m| u32::from(m.num_glyphs()))
            }
            FontType::Cff(c) => Some(c.num_glyphs()),
            FontType::Type1(_) => None,
        }
    }

    /// PdfCraft patch (107): the embedded program the facts give: a TrueType or OpenType
    /// program, or a CID-keyed CFF program drawn by CID (its charset's CIDs are what a standard
    /// order reads). Neither for a substitute, whose glyph ids are its own.
    fn facts_program(&self) -> (Option<&FontRef<'_>>, Option<&CffFontBlob>) {
        let program = match &self.font_type {
            FontType::OpenType(t) if !self.fallback => Some(t.font_ref()),
            _ => None,
        };
        let cid_cff = match &self.font_type {
            FontType::Cff(c)
                if !self.fallback
                    && c.is_cid()
                    && matches!(self.cid_to_gid_map, CidToGIdMap::Identity) =>
            {
                Some(c)
            }
            _ => None,
        };
        (program, cid_cff)
    }

    /// PdfCraft patch (107): the kind of font the facts give, from [`Self::facts_program`].
    fn kind_of(program: bool, cid_cff: bool) -> FontKind {
        if program {
            FontKind::CidTrueType
        } else if cid_cff {
            FontKind::CidCff
        } else {
            FontKind::CidOther
        }
    }

    /// PdfCraft patch (107): the kind of font ([`FontFacts::kind`]).
    pub(crate) fn font_kind(&self) -> FontKind {
        let (program, cid_cff) = self.facts_program();
        Self::kind_of(program.is_some(), cid_cff.is_some())
    }

    /// PdfCraft patch (107): for a font whose glyphs a reader can read by number (an embedded
    /// TrueType or OpenType program, or a CID-keyed CFF one), the number for `code`: the glyph
    /// id the CID draws through `/CIDToGIDMap` (nothing for a CID the map leaves out), or the
    /// CID of a CFF program. What [`CidFontProbe::number`] is tested against.
    fn glyph_number(&self, code: u32) -> Option<u32> {
        let cid = self.code_to_cid(code)?;
        match self.font_kind() {
            FontKind::CidTrueType => match &self.cid_to_gid_map {
                CidToGIdMap::Identity => Some(cid),
                CidToGIdMap::Mapped { forward, .. } => {
                    Some(forward.get(&u16::try_from(cid).ok()?)?.to_u32())
                }
            },
            FontKind::CidCff => Some(cid),
            _ => None,
        }
    }

    /// PdfCraft patch (107): `f` called with the font's facts and those of `code`, drawn as
    /// glyph `gid` ([`crate::font::Glyph::with_facts`]). Only an embedded program is given: a
    /// substitute's glyph ids are its own.
    pub(crate) fn with_facts<R>(
        &self,
        code: u32,
        gid: GlyphId,
        f: impl FnOnce(&FontFacts<'_>, &GlyphFacts<'_>) -> R,
    ) -> R {
        let (program, cid_cff) = self.facts_program();
        let kind = Self::kind_of(program.is_some(), cid_cff.is_some());
        let ids = || cid_cff.map(|c| c.charset_cids()).unwrap_or_default();
        let id_width = |cid: u32| self.widths.get(&cid).copied();
        // Codes are CIDs, and CIDs glyph ids: an identity `/CIDToGIDMap` says so of a TrueType
        // program, and a CFF program's charset must say so of a CFF one (with charset
        // `[0 34 66]`, CID 34 draws glyph 1). Only of an embedded program: a substitute's glyph
        // ids are its own.
        let identity = !self.fallback
            && self.identity_codes()
            && cid_cff.is_none_or(|c| {
                *self.cff_cids_are_glyph_ids.get_or_init(|| {
                    let cids = c.charset_cids();
                    !cids.is_empty()
                        && cids
                            .iter()
                            .enumerate()
                            .all(|(gid, &cid)| u32::try_from(gid).is_ok_and(|gid| gid == cid))
                })
            });
        let id_text = |gid: u32| identity.then(|| self.char_code_to_unicode(gid)).flatten();
        let font = FontFacts {
            // A font of an Adobe character collection names its characters by CID, through the
            // collection's UCS2 CMap (patch 84) even where that map lacks a CID.
            has_to_unicode: self.to_unicode.is_some()
                || self.identity_to_unicode
                || self.adobe_collection,
            program,
            to_unicode_checkable: self.to_unicode.is_some()
                && !self.to_unicode_is_cid_indexed
                && !self.identity_to_unicode
                && !self.adobe_collection
                && identity,
            ids: cid_cff.is_some().then_some(&ids as &dyn Fn() -> Vec<u32>),
            // By CID: a glyph id too when codes are glyph ids.
            id_width: (cid_cff.is_some() || identity)
                .then_some(&id_width as &dyn Fn(u32) -> Option<f32>),
            id_text: identity.then_some(&id_text as &dyn Fn(u32) -> Option<BfString>),
            identity_encoding: self.identity_encoding(),
            program_glyphs: self.program_glyphs(),
            substitute: self.fallback,
            ..self.dict_facts.facts(kind)
        };
        let glyph = GlyphFacts {
            gid,
            name: None,
            id: self.code_to_cid(code),
        };
        f(&font, &glyph)
    }

    /// The text a character code stands for, or `None` when the font gives none (or, for an
    /// identity `/ToUnicode` name, when the code is a control or a lone surrogate).
    pub(crate) fn char_code_to_unicode(&self, code: u32) -> Option<BfString> {
        if self.identity_to_unicode {
            // Controls and lone surrogates are not text. The same rule builds the editing
            // map, `identity_to_unicode` in crates/fonts/src/pdf.rs: keep both alike.
            return char::from_u32(code)
                .filter(|c| !c.is_control())
                .map(BfString::Char);
        }
        if let Some(to_unicode) = &self.to_unicode {
            let key = if self.to_unicode_is_cid_indexed {
                self.code_to_cid(code).unwrap_or(0)
            } else {
                code
            };
            // PdfCraft patch (85): a `/ToUnicode` written as a CID CMap (`begincidrange` /
            // `begincidchar`, whose destinations are numbers) gives the code's Unicode value as
            // that number, as glyph lookup already reads it (`map_via_unicode`) and as pdftotext
            // and PDFium extract it. ISO 32000-2 §9.10.3 has `beginbfrange` / `beginbfchar` here;
            // Word writes CID ranges, and such text extracted nothing.
            if let Some(s) = to_unicode.lookup_bf_string(key).or_else(|| {
                (1..=4)
                    .find_map(|len| {
                        to_unicode
                            .lookup_cid_code(key, len)
                            .and_then(|cid| char::from_u32(cid.to_u32()))
                    })
                    .map(BfString::Char)
            }) {
                return Some(s);
            }
        }
        // PdfCraft patch (84): then the collection's UCS2 CMap, by the code's CID.
        if let Some(ucs2) = self.ucs2.as_ref().and_then(Ucs2::cmap)
            && let Some(s) = self
                .code_to_cid(code)
                .and_then(|cid| ucs2.lookup_bf_string(cid))
        {
            return Some(s);
        }

        None
    }
}

/// PdfCraft patch (84): a collection's UCS2 CMap, parsed the first time a code needs it: a font
/// whose `/ToUnicode` maps every code it shows never parses it.
struct Ucs2 {
    data: &'static [u8],
    resolver: CMapResolverFn,
    map: OnceLock<Option<CMap>>,
}

impl Ucs2 {
    fn parse(&self) -> Option<CMap> {
        let resolver = self.resolver.clone();
        CMap::parse(self.data, move |n| (resolver)(n))
    }

    fn cmap(&self) -> Option<&CMap> {
        self.map.get_or_init(|| self.parse()).as_ref()
    }
}

impl std::fmt::Debug for Ucs2 {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Ucs2")
            .field("bytes", &self.data.len())
            .finish_non_exhaustive()
    }
}

/// The most `vert` lookups applied to one glyph: a face has one or two.
const MAX_VERTICAL_LOOKUPS: usize = 32;

/// PdfCraft patch (107): the vertical forms of an Adobe collection's characters, and a
/// substitute's glyphs for them.
///
/// A collection gives some characters a CID of their own for vertical writing: 「 is CID 686 in
/// Adobe-Japan1 and its vertical form CID 7911; 、。ー…（） and the small kana have such CIDs too.
/// A `-V` CMap (`UniJIS-UCS2-V`) picks them for a vertical column, and older documents set them
/// with `Identity-H` down a column (#7167). The UCS2 CMap gives both CIDs the same character,
/// so a substitute, which draws a CID through its character, drew the horizontal form.
///
/// A CID is a vertical form when the collection's Unicode `-V` CMap gives it for its character
/// and the `-H` CMap gives another: those CMaps say which CID each writing mode uses for a
/// character, and are among the bundled ones, so no table is added. The UTF-16 CMaps are read
/// first; the older UCS-2 ones too, for the few vertical forms only they name (Adobe-Japan1's
/// “ ‘ 〓, CIDs 8279, 8281 and 8270, which `UniJIS-UTF16-V` gives their horizontal CIDs). Such a
/// CID draws the substitute's glyph for the character through the substitute's OpenType `vert`
/// substitution (`vrt2` when it has no `vert`), as a vertical line set in that face would; a
/// face without one draws the character's ordinary glyph, as before.
struct VerticalForms {
    /// The UTF-16 `-H` and `-V` CMaps, when the resolver has them.
    unicode: Option<CMapPair>,
    /// The UCS-2 `-H` and `-V` CMaps, when the resolver has them.
    legacy: Option<CMapPair>,
    /// The script whose `vert` lookups apply first (`kana`, `hani` or `hang`).
    script: Tag,
    /// The substitute's `vert` lookups, read the first time a vertical form is drawn.
    lookups: OnceLock<Vec<u16>>,
}

/// A horizontal and a vertical CMap of one collection, parsed the first time they are read.
struct CMapPair {
    horizontal: &'static [u8],
    vertical: &'static [u8],
    resolver: CMapResolverFn,
    maps: OnceLock<Option<(CMap, CMap)>>,
}

impl CMapPair {
    fn new(
        horizontal: hayro_cmap::CMapName<'_>,
        vertical: hayro_cmap::CMapName<'_>,
        resolver: &CMapResolverFn,
    ) -> Option<Self> {
        Some(Self {
            horizontal: resolver(horizontal)?,
            vertical: resolver(vertical)?,
            resolver: resolver.clone(),
            maps: OnceLock::new(),
        })
    }

    /// The horizontal and the vertical CMap.
    fn maps(&self) -> Option<&(CMap, CMap)> {
        self.maps
            .get_or_init(|| {
                let resolver = self.resolver.clone();
                let horizontal = CMap::parse(self.horizontal, move |n| (resolver)(n))?;
                let resolver = self.resolver.clone();
                let vertical = CMap::parse(self.vertical, move |n| (resolver)(n))?;
                Some((horizontal, vertical))
            })
            .as_ref()
    }
}

impl VerticalForms {
    /// `None` for a collection without Unicode CMaps (Identity, custom ones), and when the
    /// resolver has neither the UTF-16 nor the UCS-2 pair.
    fn new(family: &CidFamily, resolver: &CMapResolverFn) -> Option<Self> {
        use hayro_cmap::CMapName;
        let (unicode, legacy, script) = match family {
            CidFamily::AdobeJapan1 => (
                (CMapName::UniJisUtf16H, CMapName::UniJisUtf16V),
                (CMapName::UniJisUcs2H, CMapName::UniJisUcs2V),
                b"kana",
            ),
            CidFamily::AdobeGB1 => (
                (CMapName::UniGbUtf16H, CMapName::UniGbUtf16V),
                (CMapName::UniGbUcs2H, CMapName::UniGbUcs2V),
                b"hani",
            ),
            CidFamily::AdobeCNS1 => (
                (CMapName::UniCnsUtf16H, CMapName::UniCnsUtf16V),
                (CMapName::UniCnsUcs2H, CMapName::UniCnsUcs2V),
                b"hani",
            ),
            CidFamily::AdobeKorea1 => (
                (CMapName::UniKsUtf16H, CMapName::UniKsUtf16V),
                (CMapName::UniKsUcs2H, CMapName::UniKsUcs2V),
                b"hang",
            ),
            CidFamily::AdobeIdentity | CidFamily::Custom { .. } => return None,
        };
        let unicode = CMapPair::new(unicode.0, unicode.1, resolver);
        let legacy = CMapPair::new(legacy.0, legacy.1, resolver);
        if unicode.is_none() && legacy.is_none() {
            return None;
        }
        Some(Self {
            unicode,
            legacy,
            script: Tag::new(script),
            lookups: OnceLock::new(),
        })
    }

    /// Whether `cid` is the vertical form of `character`, its character in the UCS2 CMap.
    fn is_vertical_form(&self, cid: u32, character: char) -> bool {
        // The UTF-16 CMaps take a character as its UTF-16 code units, one or two.
        let mut units = [0; 2];
        let (code, len) = match *character.encode_utf16(&mut units) {
            [unit] => (u32::from(unit), 2),
            [high, low] => ((u32::from(high) << 16) | u32::from(low), 4),
            _ => return false,
        };
        // Either pair may be missing or fail to parse (a caller's resolver need not have both);
        // the other still decides.
        if let Some((horizontal, vertical)) = self.unicode.as_ref().and_then(CMapPair::maps) {
            // The character's horizontal CID is no vertical form, and most CIDs drawn are that
            // one: they never read the UCS-2 CMaps.
            if horizontal.lookup_cid_code(code, len) == Some(cid) {
                return false;
            }
            if vertical.lookup_cid_code(code, len) == Some(cid) {
                return true;
            }
        }
        // The UCS-2 CMaps cover the Basic Multilingual Plane, a character's one code unit.
        len == 2
            && self.legacy.as_ref().and_then(CMapPair::maps).is_some_and(
                |(horizontal, vertical)| {
                    vertical.lookup_cid_code(code, 2) == Some(cid)
                        && horizontal.lookup_cid_code(code, 2) != Some(cid)
                },
            )
    }

    /// `glyph`, the face's glyph for a character, as the face's `vert` lookups substitute it.
    fn vertical_glyph(&self, font: &FontRef<'_>, glyph: GlyphId) -> GlyphId {
        let Ok(gsub) = font.gsub() else {
            return glyph;
        };
        let lookups = self
            .lookups
            .get_or_init(|| vertical_lookups(&gsub, self.script));
        // Each lookup applies to what the ones before it gave, as in a shaper.
        lookups.iter().fold(glyph, |glyph, &index| {
            substitute(&gsub, index, glyph).unwrap_or(glyph)
        })
    }
}

impl std::fmt::Debug for VerticalForms {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VerticalForms")
            .field("script", &self.script)
            .finish_non_exhaustive()
    }
}

/// PdfCraft patch (107): the lookups of a face's `vert` feature (`vrt2` when it has no `vert`),
/// in lookup order: the feature `script`'s default language system lists, else `DFLT`'s, else
/// every such feature of the face. Empty when it has none.
fn vertical_lookups(gsub: &Gsub<'_>, script: Tag) -> Vec<u16> {
    let Ok(features) = gsub.feature_list() else {
        return Vec::new();
    };
    let is_vertical = |index: u16| {
        features
            .feature_records()
            .get(usize::from(index))
            .filter(|r| [Tag::new(b"vert"), Tag::new(b"vrt2")].contains(&r.feature_tag()))
            .and_then(|r| r.feature(features.offset_data()).ok())
            .is_some_and(|f| !f.lookup_list_indices().is_empty())
    };
    let listed: Option<Vec<u16>> = gsub.script_list().ok().and_then(|scripts| {
        [script, Tag::new(b"DFLT")].into_iter().find_map(|tag| {
            let record = scripts
                .script_records()
                .iter()
                .find(|r| r.script_tag() == tag)?;
            let language = record
                .script(scripts.offset_data())
                .ok()?
                .default_lang_sys()?
                .ok()?;
            // The language system's required feature (0xFFFF: none) and its other features
            // (OpenType `LangSys`): a face may list `vert` as either.
            let required = Some(language.required_feature_index()).filter(|&i| i != 0xFFFF);
            let listed: Vec<u16> = required
                .into_iter()
                .chain(language.feature_indices().iter().map(|i| i.get()))
                .collect();
            // A script that lists no vertical feature leaves the choice to the next.
            listed.iter().any(|&i| is_vertical(i)).then_some(listed)
        })
    });
    for tag in [Tag::new(b"vert"), Tag::new(b"vrt2")] {
        let mut lookups: Vec<u16> = features
            .feature_records()
            .iter()
            .enumerate()
            .filter(|(i, r)| {
                r.feature_tag() == tag
                    && listed
                        .as_ref()
                        .is_none_or(|l| u16::try_from(*i).is_ok_and(|i| l.contains(&i)))
            })
            .filter_map(|(_, r)| r.feature(features.offset_data()).ok())
            .flat_map(|f| {
                f.lookup_list_indices()
                    .iter()
                    .map(|i| i.get())
                    .collect::<Vec<_>>()
            })
            .collect();
        if !lookups.is_empty() {
            lookups.sort_unstable();
            lookups.dedup();
            lookups.truncate(MAX_VERTICAL_LOOKUPS);
            return lookups;
        }
    }
    Vec::new()
}

/// PdfCraft patch (107): what lookup `index` substitutes for `glyph`, when it is a single
/// substitution (directly or through an extension) that covers it.
fn substitute(gsub: &Gsub<'_>, index: u16, glyph: GlyphId) -> Option<GlyphId> {
    let lookup = gsub
        .lookup_list()
        .ok()?
        .lookups()
        .get(usize::from(index))
        .ok()?;
    match lookup {
        SubstitutionLookup::Single(lookup) => lookup
            .subtables()
            .iter()
            .filter_map(Result::ok)
            .find_map(|s| single(&s, glyph)),
        SubstitutionLookup::Extension(lookup) => lookup
            .subtables()
            .iter()
            .filter_map(Result::ok)
            .find_map(|s| match s {
                ExtensionSubtable::Single(s) => s.extension().ok().and_then(|s| single(&s, glyph)),
                _ => None,
            }),
        _ => None,
    }
}

/// What a single substitution subtable substitutes for `glyph`, when its coverage holds it.
fn single(subtable: &SingleSubst<'_>, glyph: GlyphId) -> Option<GlyphId> {
    match subtable {
        SingleSubst::Format1(s) => {
            s.coverage().ok()?.get(glyph)?;
            // The delta is added modulo 65536 (OpenType GSUB lookup type 1, format 1).
            let id = u16::try_from(glyph.to_u32()).ok()?;
            Some(GlyphId::new(u32::from(
                id.wrapping_add(s.delta_glyph_id() as u16),
            )))
        }
        SingleSubst::Format2(s) => {
            let index = s.coverage().ok()?.get(glyph)?;
            let id = s.substitute_glyph_ids().get(usize::from(index))?.get();
            Some(GlyphId::from(id))
        }
    }
}

impl CacheKey for Type0Font {
    fn cache_key(&self) -> u128 {
        self.cache_key
    }
}

#[derive(Debug)]
enum FontType {
    /// An OpenType font.
    OpenType(OpenTypeFontBlob),
    /// A CFF font.
    Cff(CffFontBlob),
    /// A Type1 font. (Yes, there actually exist PDFs that embed a Type1 font in a
    /// CID font :))
    Type1(Type1FontBlob),
}

impl FontType {
    fn new(descriptor: &Dict<'_>) -> Option<Self> {
        // PDF has a distinction between CIDFontType0 and CIDFontType 2, with
        // specific requirements what font type can appear where. However, some
        // PDFs use wrong metadata, so we simply bruteforce without even looking
        // at the metadata.

        let data = Arc::new(program_data(descriptor)?);

        let parsed = if let Ok(_font_ref) = FontRef::from_index(data.as_ref(), 0) {
            // It's an OpenType font, either TrueType or CFF.
            Self::OpenType(OpenTypeFontBlob::new(data, 0)?)
        } else if let Some(cff) = CffFontBlob::new(data.clone()) {
            // It's a CFF font.
            Self::Cff(cff)
        } else if let Some(t1) = Type1FontBlob::new(data) {
            // It's a Type1 (PFB) font.
            Self::Type1(t1)
        } else {
            return None;
        };

        Some(parsed)
    }
}

/// The embedded program stream of a CID font's descriptor: `/FontFile2`, else `/FontFile3`,
/// else `/FontFile` (whichever is there first, read or not).
fn program_stream<'a>(descriptor: &Dict<'a>) -> Option<Stream<'a>> {
    descriptor
        .get::<Stream<'_>>(FONT_FILE2)
        .or_else(|| descriptor.get::<Stream<'_>>(FONT_FILE3))
        // See PDFBOX-2599. Apparently, Acrobat accepts this as well.
        .or_else(|| descriptor.get::<Stream<'_>>(FONT_FILE))
}

/// The embedded program of a CID font's descriptor ([`program_stream`]), decoded.
fn program_data(descriptor: &Dict<'_>) -> Option<Vec<u8>> {
    Some(program_stream(descriptor)?.decoded().ok()?.into_owned())
}

/// PdfCraft patch (107): what [`FontType::new`] makes of an embedded program, as far as
/// [`CidFontProbe`] needs it: an OpenType font (TrueType or CFF outlines) and its `maxp` glyph
/// count, or a bare CFF font, whether it is CID-keyed and its glyph count.
#[derive(Clone, Copy, Debug)]
enum SurveyProgram {
    OpenType(Option<u32>),
    Cff { cid_keyed: bool, glyphs: u32 },
}

impl SurveyProgram {
    /// `None` when [`FontType::new`] would not read the program as either (a Type 1 program,
    /// one it rejects, or bytes that are no program): the font is then not counted.
    fn read(stream: &Stream<'_>) -> Option<Self> {
        let data = stream.decoded().ok()?;
        // As `FontType::new`: an OpenType font if it parses as one (and is then rejected or
        // read), else a CFF font.
        if FontRef::from_index(&data, 0).is_ok() {
            return OpenTypeFontBlob::probe(&data, 0).map(Self::OpenType);
        }
        let (cid_keyed, glyphs) = CffFontBlob::probe(&data)?;
        Some(Self::Cff { cid_keyed, glyphs })
    }
}

/// PdfCraft patch (107): whether font dictionary `dict` is a Type 0 font, as the page's font
/// dispatch reads `/Subtype`.
fn is_type0(dict: &Dict<'_>) -> bool {
    dict.get::<Name<'_>>(SUBTYPE)
        .is_some_and(|s| s.as_ref() == b"Type0")
}

/// PdfCraft patch (107): whether `dict`'s `/Encoding` names the predefined `Identity-H` or
/// `Identity-V` CMap (ISO 32000-2 §9.7.5.2), not an embedded CMap that calls itself so.
fn names_identity_cmap(dict: &Dict<'_>) -> bool {
    dict.get::<Name<'_>>(ENCODING)
        .is_some_and(|n| matches!(n.as_ref(), b"Identity-H" | b"Identity-V"))
}

/// PdfCraft patch (107): the programs and `/CIDToGIDMap` streams [`CidFontProbe::read`] has
/// read, by object: a document's font objects often share a descendant font, and so its
/// program, which is then decoded once rather than once per font object. Keep one per document.
#[derive(Default)]
pub struct CidProbeCache {
    programs: HashMap<ObjectIdentifier, Option<SurveyProgram>>,
    maps: HashMap<ObjectIdentifier, Option<ProbeMap>>,
}

/// PdfCraft patch (107): a decoded `/CIDToGIDMap` stream as [`CidFontProbe::number`] reads it:
/// how many two-byte entries the stream holds, and the glyph id of each CID below 65,536 that
/// has one. Like the font's own map, a stream of more than 65,536 entries numbers them modulo
/// 65,536 and the last one with a number wins, so only those entries are kept, at most 128 KiB
/// whatever the stream's length.
#[derive(Clone, Debug)]
struct ProbeMap {
    entries: usize,
    /// Big-endian glyph ids, CID `n` at bytes `2n` and `2n + 1`.
    glyphs: Arc<[u8]>,
}

impl ProbeMap {
    fn new(data: &[u8]) -> Self {
        let entries = data.len() / 2;
        let kept = entries.min(65_536);
        let mut glyphs = Vec::with_capacity(kept.saturating_mul(2));
        for cid in 0..kept {
            // The last entry numbered `cid` modulo 65,536.
            let last = (entries.saturating_sub(1).saturating_sub(cid) / 65_536)
                .checked_mul(65_536)
                .and_then(|wraps| cid.checked_add(wraps));
            let pair = last
                .and_then(|i| i.checked_mul(2))
                .and_then(|at| data.get(at..at.checked_add(2)?));
            glyphs.extend_from_slice(pair.unwrap_or(&[0, 0]));
        }
        Self {
            entries,
            glyphs: Arc::from(glyphs),
        }
    }
}

impl CidProbeCache {
    /// How many program streams have been read (each decoded and checked once).
    pub fn programs_read(&self) -> usize {
        self.programs.len()
    }
}

impl std::fmt::Debug for CidProbeCache {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CidProbeCache")
            .field("programs", &self.programs.len())
            .field("maps", &self.maps.len())
            .finish()
    }
}

/// PdfCraft patch (107): what a Type 0 font whose codes are CIDs says about its glyphs, read
/// from its dictionary without building the font, as the built font's facts give it
/// ([`FontFacts::kind`], [`FontFacts::program_glyphs`], and the number of each code's glyph:
/// [`crate::font::GlyphFacts::gid`] of a TrueType program, [`crate::font::GlyphFacts::id`] of a
/// CFF one). For a reader that surveys the fonts of a whole document, most of which no page it
/// reads draws: a built font (its widths, its hinting instance, a copy of its program) costs far
/// more than this does.
#[derive(Debug)]
pub struct CidFontProbe {
    /// [`FontKind::CidTrueType`] or [`FontKind::CidCff`].
    kind: FontKind,
    /// [`FontFacts::program_glyphs`].
    glyphs: Option<u32>,
    /// A TrueType font's `/CIDToGIDMap` stream, decoded (`None`: the identity map).
    map: Option<ProbeMap>,
}

impl CidFontProbe {
    /// The probe of Type 0 font `dict`, when the interpreter would build it as a font whose
    /// codes are CIDs and whose glyphs are read by number: an `Identity-H` or `Identity-V`
    /// encoding, a descendant whose CIDs are not of an Adobe character collection, and an
    /// embedded program read as a TrueType or OpenType one ([`FontKind::CidTrueType`]) or a
    /// CID-keyed CFF one drawn by CID ([`FontKind::CidCff`]). `None` for any other font, a
    /// substitute's included. Reads the program (it decodes it and checks it as the font would)
    /// and the map once per object, through `seen`, and nothing else of them.
    pub fn read(dict: &Dict<'_>, seen: &mut CidProbeCache) -> Option<Self> {
        if !is_type0(dict) || !names_identity_cmap(dict) {
            return None;
        }
        let descendant = dict
            .get::<Array<'_>>(DESCENDANT_FONTS)?
            .iter::<Dict<'_>>()
            .next()?;
        // The identity CMaps name the Adobe-Identity collection, which `Type0Font::new` passes
        // over for the descendant's `/CIDSystemInfo`.
        if read_cid_system_info(&descendant).is_some_and(|cc| cc.family.ucs2_cmap().is_some()) {
            return None;
        }
        let descriptor = descendant
            .get::<Dict<'_>>(FONT_DESC)
            .unwrap_or_default();
        let stream = program_stream(&descriptor)?;
        let program = *seen
            .programs
            .entry(stream.obj_id())
            .or_insert_with(|| SurveyProgram::read(&stream));
        // As `CidToGIdMap::new`: a stream that decodes is a map; anything else is the identity.
        let map = descendant
            .get::<Stream<'_>>(CID_TO_GID_MAP)
            .and_then(|s| {
                seen.maps
                    .entry(s.obj_id())
                    .or_insert_with(|| s.decoded().ok().map(|d| ProbeMap::new(d.as_ref())))
                    .clone()
            });
        match program? {
            SurveyProgram::OpenType(glyphs) => Some(Self {
                kind: FontKind::CidTrueType,
                glyphs,
                map,
            }),
            SurveyProgram::Cff { cid_keyed, glyphs } => {
                (cid_keyed && map.is_none()).then_some(Self {
                    kind: FontKind::CidCff,
                    glyphs: Some(glyphs),
                    map: None,
                })
            }
        }
    }

    /// The kind of font: [`FontKind::CidTrueType`] or [`FontKind::CidCff`].
    pub fn kind(&self) -> FontKind {
        self.kind
    }

    /// How many glyphs the embedded program has ([`FontFacts::program_glyphs`]).
    pub fn glyphs(&self) -> Option<u32> {
        self.glyphs
    }

    /// The number of the glyph `code` draws: the CID (the code, through an identity CMap) of a
    /// CFF font; the glyph id a TrueType font's map gives it, nothing for a CID the map leaves
    /// out. Like the font's own `/CIDToGIDMap`, a map of more than 65,536 entries numbers its
    /// entries modulo 65,536, the last one with a number winning.
    pub fn number(&self, code: u16) -> Option<u32> {
        let Some(map) = self.map.as_ref() else {
            return Some(u32::from(code));
        };
        let cid = usize::from(code);
        if cid >= map.entries {
            return None;
        }
        let at = cid.checked_mul(2)?;
        let bytes = map.glyphs.get(at..at.checked_add(2)?)?;
        let (Some(&hi), Some(&lo)) = (bytes.first(), bytes.get(1)) else {
            return None;
        };
        Some(u32::from(u16::from_be_bytes([hi, lo])))
    }
}

/// PdfCraft patch (107), a test hook: Type 0 font `dict` built as a page draws it, and asked
/// what [`CidFontProbe`] reads without building it: the kind of font, the program's glyph count
/// and the number of the glyph each of `codes` draws (`None` for a font that is not
/// `Identity-H` or `Identity-V`, names its characters through an Adobe character collection, or
/// is of another kind). Equal answers show a probe reads a font as the page draws it.
#[doc(hidden)]
pub fn built_cid_font_numbers(
    dict: &Dict<'_>,
    settings: &crate::InterpreterSettings,
    codes: impl IntoIterator<Item = u16>,
) -> Option<(FontKind, Option<u32>, Vec<Option<u32>>)> {
    // A page draws only a `/Type0` dictionary as a Type 0 font.
    if !is_type0(dict) {
        return None;
    }
    let font = Type0Font::new(dict, &settings.font_resolver, &settings.cmap_resolver)?;
    let kind = font.font_kind();
    (font.identity_encoding()
        && !font.adobe_collection
        && matches!(kind, FontKind::CidTrueType | FontKind::CidCff))
    .then(|| {
        let numbers = codes
            .into_iter()
            .map(|c| font.glyph_number(u32::from(c)))
            .collect();
        (kind, font.program_glyphs(), numbers)
    })
}

/// PdfCraft patch (107), a verification hook: Type 0 font `dict` built as a page draws it, and
/// the CIDs of its CID-keyed CFF program's charset in glyph order, as its facts give them
/// ([`FontFacts::ids`]); `None` for a dictionary a page doesn't draw as a Type 0 font, or a font
/// that can't be built or isn't a CID-keyed CFF font ([`FontKind::CidCff`]). For a reader's
/// report on fonts its document survey counts without building them ([`CidFontProbe`] reads no
/// charset).
#[doc(hidden)]
pub fn built_cid_font_charset(
    dict: &Dict<'_>,
    settings: &crate::InterpreterSettings,
) -> Option<Vec<u32>> {
    // A page draws only a `/Type0` dictionary as a Type 0 font.
    if !is_type0(dict) {
        return None;
    }
    let font = Type0Font::new(dict, &settings.font_resolver, &settings.cmap_resolver)?;
    let (_, cid_cff) = font.facts_program();
    cid_cff.map(|c| c.charset_cids())
}

#[derive(Debug, Default)]
enum CidToGIdMap {
    #[default]
    Identity,
    Mapped {
        forward: HashMap<u16, GlyphId>,
        inverse: HashMap<GlyphId, u16>,
    },
}

impl CidToGIdMap {
    fn new(dict: &Dict<'_>) -> Option<Self> {
        if let Some(name) = dict.get::<Name<'_>>(CID_TO_GID_MAP) {
            if name.deref() == IDENTITY {
                Some(Self::Identity)
            } else {
                None
            }
        } else if let Some(stream) = dict.get::<Stream<'_>>(CID_TO_GID_MAP) {
            let decoded = stream.decoded().ok()?;
            let mut forward = HashMap::new();
            let mut inverse = HashMap::new();

            for (cid, gid) in decoded.chunks_exact(2).enumerate() {
                let gid = GlyphId::new(u16::from_be_bytes([gid[0], gid[1]]) as u32);

                forward.insert(cid as u16, gid);
                inverse.insert(gid, cid as u16);
            }

            Some(Self::Mapped { forward, inverse })
        } else {
            None
        }
    }

    fn map(&self, code: u16) -> GlyphId {
        match self {
            Self::Identity => GlyphId::new(code as u32),
            Self::Mapped { forward, .. } => forward.get(&code).copied().unwrap_or(GlyphId::NOTDEF),
        }
    }

    fn inverse_map(&self, gid: GlyphId) -> u16 {
        match self {
            Self::Identity => gid.to_u32() as u16,
            Self::Mapped { inverse, .. } => {
                inverse.get(&gid).copied().unwrap_or(gid.to_u32() as u16)
            }
        }
    }
}

/// PdfCraft patch: Variation Selectors (U+FE00–U+FE0F) and their supplement (U+E0100–U+E01EF).
fn is_variation_selector(c: char) -> bool {
    matches!(c, '\u{FE00}'..='\u{FE0F}' | '\u{E0100}'..='\u{E01EF}')
}

/// PdfCraft patch: whether `name`, a `/BaseFont` without its subset tag, is one of the four
/// faces of Arial or Times New Roman as exporters name them: `ArialMT`, `Arial-BoldMT`,
/// `Arial-ItalicMT`, `Arial-BoldItalicMT`, `TimesNewRomanPSMT`, `TimesNewRomanPS-BoldMT` and so
/// on, or `Arial` or `TimesNewRoman` followed by `,Bold`, `,Italic` or `,BoldItalic`. Both
/// number their first 258 glyphs in the standard Macintosh order. Arial Narrow, Arial Black,
/// Arial Unicode MS and Arial Rounded are other fonts, numbered their own way. Letter case
/// doesn't matter, `MT` included.
fn numbers_glyphs_in_mac_order(name: &str) -> bool {
    let (family, style) = name.split_once([',', '-', ' ']).unwrap_or((name, ""));
    let style: String = style
        .chars()
        .filter(|c| !matches!(c, ',' | '-' | ' '))
        .collect();
    ["Arial", "TimesNewRoman", "TimesNewRomanPS"]
        .iter()
        .any(|f| without_mt(family).eq_ignore_ascii_case(f))
        && ["", "Regular", "Bold", "Italic", "BoldItalic"]
            .iter()
            .any(|s| without_mt(&style).eq_ignore_ascii_case(s))
}

/// PdfCraft patch: `name` without a trailing `MT` in any letter case (Monotype's mark in
/// PostScript names such as `ArialMT`).
fn without_mt(name: &str) -> &str {
    name.len()
        .checked_sub(2)
        .and_then(|stem| Some((name.get(..stem)?, name.get(stem..)?)))
        .filter(|(_, suffix)| suffix.eq_ignore_ascii_case("MT"))
        .map_or(name, |(stem, _)| stem)
}

/// PdfCraft patch: the largest CID (ISO 32000-2 §9.7.2; CIDs are at most two bytes).
const MAX_CID: u32 = 65_535;

fn read_widths(arr: &Array<'_>) -> Option<HashMap<u32, f32>> {
    let mut map = HashMap::new();
    let mut iter = arr.flex_iter();

    loop {
        if let Some((mut first, range)) = iter.next::<(u32, Array<'_>)>() {
            for width in range.iter::<f32>() {
                if first > MAX_CID {
                    break;
                }
                map.insert(first, width);
                first = first.checked_add(1)?;
            }
        } else if let Some((first, second, width)) = iter.next::<(u32, u32, f32)>() {
            // PdfCraft patch: CIDs stop at 65535. A corrupt range such as
            // `0 4294967295 500` inserted billions of entries (found by fuzzing).
            for i in first..=second.min(MAX_CID) {
                map.insert(i, width);
            }
        } else {
            break;
        }
    }

    Some(map)
}

fn read_widths2(arr: &Array<'_>) -> Option<HashMap<u32, [f32; 3]>> {
    let mut map = HashMap::new();
    let mut iter = arr.flex_iter();

    loop {
        if let Some((mut first, range)) = iter.next::<(u32, Array<'_>)>() {
            let mut iter = range.iter::<f32>();

            while let Some(w) = iter.next() {
                // PdfCraft patch: as in `read_widths`, checked before the run's metrics are
                // read. Without it, a run starting at 4294967295 overflowed `first` and
                // discarded the whole /W2 table.
                if first > MAX_CID {
                    break;
                }
                let v1 = iter.next()?;
                let v2 = iter.next()?;
                map.insert(first, [w, v1, v2]);
                first = first.checked_add(1)?;
            }
        } else if let Some((first, second, w, v1, v2)) = iter.next::<(u32, u32, f32, f32, f32)>() {
            // PdfCraft patch: as in `read_widths`.
            for i in first..=second.min(MAX_CID) {
                map.insert(i, [w, v1, v2]);
            }
        } else {
            break;
        }
    }

    Some(map)
}

fn read_cid_system_info(descendant_font: &Dict<'_>) -> Option<CharacterCollection> {
    let info = descendant_font.get::<Dict<'_>>(CIDSYSTEMINFO)?;
    let registry = info.get::<object::String<'_>>(REGISTRY)?;
    let ordering = info.get::<object::String<'_>>(ORDERING)?;
    let supplement = info.get::<i32>(SUPPLEMENT).unwrap_or(0);
    let family = CidFamily::from_registry_ordering(registry.deref(), ordering.deref());

    Some(CharacterCollection { family, supplement })
}

fn read_encoding(object: &Object<'_>, cmap_resolver: &CMapResolverFn) -> Option<CMap> {
    // TODO: Support fetching CMaps referenced via `usecmap` in the PDF.
    match object {
        Object::Name(n) => {
            let cmap_type = hayro_cmap::CMapName::from_bytes(n.deref());
            match cmap_type {
                hayro_cmap::CMapName::IdentityH => Some(CMap::identity_h()),
                hayro_cmap::CMapName::IdentityV => Some(CMap::identity_v()),
                _ => {
                    let data = (cmap_resolver)(cmap_type)?;
                    let resolver = cmap_resolver.clone();
                    CMap::parse(data, move |n| (resolver)(n))
                }
            }
        }
        Object::Stream(s) => {
            let decoded = s.decoded().ok()?;
            let resolver = cmap_resolver.clone();
            CMap::parse(&decoded, move |n| (resolver)(n))
        }
        _ => None,
    }
}

/// PdfCraft patch test (ported from craft-libs): a /W2 run whose first CID is past `MAX_CID`
/// is skipped and the rest of the table kept.
#[cfg(test)]
mod tests {
    use super::read_widths2;
    use hayro_syntax::object::{Array, FromBytes};

    #[test]
    fn w2_run_past_the_largest_cid_keeps_the_rest_of_the_table() {
        let arr =
            Array::from_bytes(b"[4294967295 [1000 500] 10 [900 450 860] 20 30 800 400 870]")
                .unwrap();
        let map = read_widths2(&arr).unwrap();

        assert_eq!(map.get(&4_294_967_295), None);
        assert_eq!(map.get(&10), Some(&[900.0, 450.0, 860.0]));
        assert_eq!(map.get(&25), Some(&[800.0, 400.0, 870.0]));
        assert_eq!(map.len(), 12);
    }
}

#[cfg(test)]
mod width_tests {
    use super::*;
    use hayro_syntax::Pdf;
    use hayro_syntax::object::ObjectIdentifier;

    /// A PDF whose object 5 is `array`, for what references in it can reach.
    fn with_array(array: &str) -> Pdf {
        let pdf = format!(
            "%PDF-1.7\n1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj\n\
             2 0 obj << /Type /Pages /Kids [3 0 R] /Count 1 >> endobj\n\
             3 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 10 10] >> endobj\n\
             4 0 obj 20 endobj\n5 0 obj {array} endobj\n6 0 obj 22 endobj\n\
             7 0 obj 7 0 R endobj\n8 0 obj 9 0 R endobj\n9 0 obj 8 0 R endobj\n\
             10 0 obj 4 0 R endobj\n11 0 obj [500 600] endobj\n12 0 obj [-1000 500 880] endobj\n\
             trailer << /Root 1 0 R >>\n%%EOF\n"
        );
        Pdf::new(pdf.into_bytes()).unwrap()
    }

    /// `/W` and `/W2` read groups of items, and either kind can start with a reference: taken for
    /// the whole group it was lost, with all that followed, and those glyphs fell back to `/DW`.
    #[test]
    fn a_width_group_can_start_with_a_reference() {
        let widths = |array: &str| {
            let pdf = with_array(array);
            let array = pdf.xref().get::<Array<'_>>(ObjectIdentifier::new(5, 0)).unwrap();
            let mut read: Vec<_> = read_widths(&array).unwrap().into_iter().collect();
            read.sort_by_key(|(cid, _)| *cid);
            read
        };
        let by_list = vec![(20, 500.0), (21, 600.0)];
        assert_eq!(widths("[20 [500 600]]"), by_list);
        assert_eq!(widths("[4 0 R [500 600]]"), by_list);
        let by_range = vec![(20, 700.0), (21, 700.0), (22, 700.0)];
        assert_eq!(widths("[20 22 700]"), by_range);
        assert_eq!(widths("[4 0 R 22 700]"), by_range);
        assert_eq!(widths("[4 0 R 6 0 R 700]"), by_range);
        assert_eq!(widths("[1 [100] 4 0 R [500 600]]"), vec![(1, 100.0), (20, 500.0), (21, 600.0)], "after a group");

        let vertical = |array: &str| {
            let pdf = with_array(array);
            let array = pdf.xref().get::<Array<'_>>(ObjectIdentifier::new(5, 0)).unwrap();
            let mut read: Vec<_> = read_widths2(&array).unwrap().into_iter().collect();
            read.sort_by_key(|(cid, _)| *cid);
            read
        };
        let by_list = vec![(20, [-1000.0, 500.0, 880.0])];
        assert_eq!(vertical("[20 [-1000 500 880]]"), by_list);
        assert_eq!(vertical("[4 0 R [-1000 500 880]]"), by_list);
        let by_range = vec![(20, [-900.0, 400.0, 800.0]), (21, [-900.0, 400.0, 800.0]), (22, [-900.0, 400.0, 800.0])];
        assert_eq!(vertical("[20 22 -900 400 800]"), by_range);
        assert_eq!(vertical("[4 0 R 22 -900 400 800]"), by_range);

        // A group's list can be given by reference too, and a reference to a reference is what it
        // names.
        let by_list = vec![(20, 500.0), (21, 600.0)];
        assert_eq!(widths("[20 11 0 R]"), by_list);
        assert_eq!(widths("[10 0 R [500 600]]"), by_list);
        assert_eq!(widths("[10 0 R 11 0 R]"), by_list);
        assert_eq!(vertical("[20 12 0 R]"), vec![(20, [-1000.0, 500.0, 880.0])]);

        // A reference that only leads back to itself holds no number, so those glyphs keep `/DW`.
        for array in ["[7 0 R [500 600]]", "[8 0 R [500 600]]", "[20 7 0 R 700]", "[7 0 R 8 0 R 700]", "[20 [7 0 R 600]]"] {
            assert!(widths(array).is_empty(), "{array}");
        }
        for array in ["[7 0 R [-1000 500 880]]", "[8 0 R 22 -900 400 800]", "[20 [7 0 R 500 880]]"] {
            assert!(vertical(array).is_empty(), "{array}");
        }
    }
}
