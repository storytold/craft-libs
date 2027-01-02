use crate::font::blob::{CffFontBlob, OpenTypeFontBlob, Type1FontBlob};
use crate::font::generated::glyph_names;
use crate::font::standard_font::{COMPOSITE_GLYPH_BASE, composed_outline, composite_id, select_standard_font};
use crate::font::{
    CharCode, FallbackFontQuery, FontFlags, FontQuery, read_cmap, read_to_unicode, stretch_glyph,
    strip_subset_prefix,
};
use crate::{CMapResolverFn, CacheKey, FontResolverFn};
use hayro_cmap::{BfString, CMap, CharacterCollection, CidFamily, WritingMode};
use hayro_syntax::object;
use hayro_syntax::object::Dict;
use hayro_syntax::object::Name;
use hayro_syntax::object::Stream;
use hayro_syntax::object::dict::keys::*;
use hayro_syntax::object::{Array, Object};
use kurbo::{BezPath, Vec2};
use skrifa::attribute::Style;
use skrifa::charmap::MapVariant;
use skrifa::raw::TableProvider;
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
    /// PdfCraft patch (mac-order routes): an Arial or a Times New Roman the PDF doesn't embed,
    /// as a TrueType CID font (`CIDFontType2`) whose CIDs aren't of an Adobe character
    /// collection. Its CIDToGIDMap gives glyph indexes in the author's font, which numbers
    /// its first 258 glyphs in the standard Macintosh order of the TrueType `post` table
    /// (#5889, #6449), with the verified above-258 blocks of `MacFace::unicode` (#9371).
    mac_face: Option<MacFace>,
    /// Whether a non-embedded stand-in chosen from the font name or descriptor is italic/oblique.
    substitute_italic: bool,
}

impl Type0Font {
    /// Reads a Type 0 font from its dictionary: the descendant CID font, the encoding CMap and
    /// the code-to-Unicode map (`/ToUnicode`, the `/Identity-H` name, or the UCS2 CMap).
    pub(crate) fn new(
        dict: &Dict<'_>,
        font_resolver: &FontResolverFn,
        cmap_resolver: &CMapResolverFn,
    ) -> Option<Self> {
        let cmap = read_cmap(&dict.get::<Object<'_>>(ENCODING)?, cmap_resolver)?;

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

        let adobe_collection = character_collection
            .as_ref()
            .is_some_and(|cc| cc.family.ucs2_cmap().is_some());
        let true_type = descendant_font
            .get::<Name<'_>>(SUBTYPE)
            .is_some_and(|s| s.deref() == CID_FONT_TYPE2);

        let (font_type, fallback, substitute_italic) = match FontType::new(&font_descriptor) {
            Some(ft) => (ft, false, false),
            None => {
                let standard = select_standard_font(dict, &font_descriptor).map(|(s, _)| s);
                // PdfCraft patch: the CIDs of a TrueType CID font of no Adobe collection are glyph
                // ids in the font it names, which only that very font draws (#6340: an AutoCAD
                // `ArialMT` of collection `PDFAUTOCAD-Indentity0`). Asked for by the standard
                // font its name stands for, the resolver could not answer with that font; the
                // fallback query carries the standard font for when it has none.
                let (query, substitute_italic) = match standard {
                    Some(standard) if adobe_collection || !true_type => {
                        (FontQuery::Standard(standard), standard.is_italic())
                    }
                    standard => {
                        // PdfCraft patch: the style comes from the descendant's descriptor.
                        let mut query =
                            FallbackFontQuery::with_descriptor(dict, Some(font_descriptor.clone()));
                        query.character_collection = character_collection.clone();
                        // PdfCraft patch: a resolver can tell a TrueType CIDFont from a CFF one.
                        // Outside the predefined Chinese, Japanese and Korean collections, the
                        // CIDs of a TrueType one are glyph ids of the font it names, so a resolver
                        // reads this together with `character_collection`.
                        query.is_cid_font_type2 = true_type;
                        query.standard_font = standard;
                        // The stand-in when the resolver has no face by this name.
                        let is_italic = standard.map_or(query.is_italic, |s| s.is_italic());

                        warn!(
                            "unable to load CID font {} ({:?}), attempting fallback",
                            query.post_script_name.as_deref().unwrap_or("(no name)"),
                            dict.obj_id()
                        );

                        (FontQuery::Fallback(query), is_italic)
                    }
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

        // PdfCraft patch (107): only a substitute draws a CID through its character, and so
        // loses the vertical form the CID names; an embedded program has the CID's own glyph.
        let vertical_forms = character_collection
            .as_ref()
            .filter(|_| fallback)
            .and_then(|cc| VerticalForms::new(&cc.family, cmap_resolver));

        let postscript_name = dict
            .get::<Name<'_>>(BASE_FONT)
            .map(|n| strip_subset_prefix(n.as_str()).to_string());

        // PdfCraft patch (mac-order routes): the descendant names the font program itself; a
        // Type 0 font's own `/BaseFont` may carry the CMap's name after it. Only an unembedded
        // (fallback) TrueType descendant outside an Adobe collection qualifies: an embedded
        // subset's glyphs are reached by index, and an Adobe collection's numbering is its
        // own (guarded at `map_code`).
        let mac_face = (fallback
            && !adobe_collection
            && true_type)
            .then(|| {
                descendant_font
                    .get::<Name<'_>>(BASE_FONT)
                    .and_then(|n| mac_face(strip_subset_prefix(n.as_str())))
            })
            .flatten();

        // Extract font flags from descriptor
        let font_flags = font_descriptor
            .get::<u32>(FLAGS)
            .and_then(FontFlags::from_bits);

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
            mac_face,
            substitute_italic,
        })
    }

    pub(crate) fn map_code(&self, code: CharCode) -> GlyphId {
        let Some(cid) = self.code_to_cid(code) else {
            return GlyphId::NOTDEF;
        };

        // PdfCraft patch (mac-order routes): for an unembedded Arial/Times the author's glyph
        // order, not an identity /ToUnicode, says what a code draws — issue5801's codes are
        // Mac-order glyph indexes under an identity map, so Unicode-first drew '3' for P.
        // The name route covers the standard 258; the verified blocks cover Cyrillic and
        // Latin Extended above it. Both key by the author glyph index the CIDToGIDMap
        // gives (computed once; a CID that does not fit or map skips both routes, as the
        // Unicode rescue below allows). Fonts whose codes are UTF-16 code units under a
        // `/ToUnicode /Identity-H` name are the exception: there the Unicode route is
        // authoritative and the Mac order must not reinterpret the codes.
        if let Some(face) = self.mac_face
            && !self.identity_to_unicode
            && let Some(gid) = u16::try_from(cid).ok().map(|c| self.cid_to_gid_map.map(c))
        {
            if let Some(glyph) = self.mac_name_glyph(gid) {
                return glyph;
            }
            if let Some(glyph) = self.mac_block_glyph(face, gid) {
                return glyph;
            }
        }

        if self.fallback
            && let Some(glyph) = self.map_via_unicode(code, cid)
        {
            // Yay, Unicode worked!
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

        // Craft patch (used CMaps): a CID above `MAX_CID` has no glyph.
        let Ok(cid) = u16::try_from(cid) else {
            return GlyphId::NOTDEF;
        };

        match &self.font_type {
            FontType::OpenType(_) => self.cid_to_gid_map.map(cid),
            FontType::Cff(c) => {
                if c.is_cid() {
                    // Very confusing stuff going on here, see https://github.com/mozilla/pdf.js/pull/15563.
                    // The PDF spec makes it sounds like cid-to-gid map should only be used for TrueType fonts,
                    // but Acrobat also seems to support it for CFF fonts with some weird behavior.
                    if matches!(self.cid_to_gid_map, CidToGIdMap::Identity) {
                        c.glyph_index_by_cid(cid).unwrap_or(GlyphId::NOTDEF)
                    } else {
                        let gid = GlyphId::new(u32::from(cid));
                        GlyphId::new(u32::from(self.cid_to_gid_map.inverse_map(gid)))
                    }
                } else {
                    self.cid_to_gid_map.map(cid)
                }
            }
            // Maybe we need similar processing to CFF fonts? But since
            // Type1 fonts are invalid anyway, let's just ignore for now.
            FontType::Type1(_) => GlyphId::new(u32::from(cid)),
        }
    }

    /// The text that `/ToUnicode`, or the collection's UCS2 `CMap` in its place, gives `code`,
    /// whose CID is `cid`.
    fn to_unicode_text(&self, code: CharCode, cid: u32) -> Option<BfString> {
        let to_unicode = self.to_unicode.as_ref()?;
        // PdfCraft patch (85): a `/ToUnicode` written as a CID CMap (`begincidrange` /
        // `begincidchar`, whose destinations are numbers) gives the code's Unicode value as
        // that number, as pdftotext and PDFium extract it. ISO 32000-2 §9.10.3 has
        // `beginbfrange` / `beginbfchar` here; Word writes CID ranges, and such text extracted
        // nothing.
        // Craft patch (unmapped codes): only a numeric range can supply text on this path.
        // The CID lookup's bf fallback can accept a text entry written at a different length.
        let number = |key, len| {
            to_unicode
                .lookup_cid_code_in_ranges(key, len)
                .and_then(char::from_u32)
                .map(BfString::Char)
        };
        let of_any_length = |key| {
            // A length-independent lookup also accepts the CID lookup's bf fallback.
            to_unicode.lookup_bf_string(key).or_else(|| {
                (1..=4).find_map(|len| {
                    to_unicode
                        .lookup_cid_code(key, len)
                        .and_then(char::from_u32)
                        .map(BfString::Char)
                })
            })
        };

        // UCS2 maps are indexed by CIDs, while embedded `ToUnicode` maps are
        // indexed by character code.
        if self.to_unicode_is_cid_indexed {
            return of_any_length(cid);
        }
        // Craft patch (unmapped codes): the bf entry of the code's own length first. Some files write
        // the entries with another length than the codes have; such an entry is this code's unless
        // a code of another length has the same value and a CID.
        to_unicode
            .lookup_bf_string_of_len(code.value, code.len)
            .or_else(|| {
                let shared = (1..=4).any(|len| {
                    len != code.len && self.encoding.lookup_cid_code(code.value, len).is_some()
                });
                if shared {
                    number(code.value, code.len)
                } else {
                    of_any_length(code.value)
                }
            })
    }

    /// Map a character code to a glyph ID
    /// by first getting its Unicode and then looking up the codepoint in the
    /// font's cmap. `cid` is the code's CID.
    fn map_via_unicode(&self, code: CharCode, cid: u32) -> Option<GlyphId> {
        let (character, selector) = self
            .to_unicode_text(code, cid)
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
                        if self.mac_face.is_none() || c.is_cid() || selector.is_some() {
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

    /// PdfCraft patch (mac-order routes): the substitute's glyph for the author's glyph at
    /// `gid`, found by that glyph's name in the standard Macintosh order. `None` past the
    /// 258 glyphs the order names, for a `.notdef` name (a mapped-missing CID the Unicode
    /// route may still rescue), and for an OpenType name with no single-character mapping;
    /// `.notdef` for a name the substitute has no glyph for. The name and its space alias
    /// are computed before branching on the substitute kind: CFF substitutes are keyed by
    /// name, OpenType substitutes are reached name → character (AFL) → cmap, which also
    /// draws the `fi`/`fl` ligature codepoints U+FB01/U+FB02 that the Unicode route's
    /// string path cannot. Mac faces are never of an Adobe collection, so `vertical_forms`
    /// is `None` here and no vertical-form handling is owed.
    fn mac_name_glyph(&self, gid: GlyphId) -> Option<GlyphId> {
        let name = *DEFAULT_GLYPH_NAMES.get(usize::try_from(gid.to_u32()).ok()?)?;
        if name == ".notdef" {
            return None;
        }
        // `.null` and `nonmarkingreturn` draw nothing, and `nonbreakingspace` is a space.
        let name = match name {
            ".null" | "nonmarkingreturn" | "nonbreakingspace" => "space",
            name => name,
        };
        // The name's character, where the AFL gives exactly one (ligature names give their
        // single ligature codepoint).
        let single_char = |name: &str| -> Option<char> {
            let s = glyph_names::get(name)?;
            let mut chars = s.chars();
            let ch = chars.next()?;
            if chars.next().is_some() {
                return None;
            }
            Some(ch)
        };
        match &self.font_type {
            FontType::Cff(c) if !c.is_cid() => Some(
                c.glyph_index_by_name(name)
                    .or_else(|| {
                        let ch = single_char(name)?;
                        composite_id(u32::from(ch), name, |n| c.glyph_index_by_name(n))
                    })
                    .unwrap_or(GlyphId::NOTDEF),
            ),
            FontType::OpenType(t) => {
                let ch = single_char(name)?;
                // The AFL gives `Omega` as U+2126 (OHM SIGN), which some substitutes omit
                // while mapping its canonically equivalent U+03A9 (GREEK CAPITAL OMEGA).
                let glyph = t
                    .font_ref()
                    .charmap()
                    .map(ch)
                    .or_else(|| (ch == '\u{2126}').then(|| t.font_ref().charmap().map('\u{03A9}')).flatten());
                Some(glyph.unwrap_or(GlyphId::NOTDEF))
            }
            _ => None,
        }
    }

    /// PdfCraft patch (mac-order routes): the substitute's glyph for an author glyph index
    /// in `face`'s verified above-258 blocks (`MacFace::unicode`), resolved by character.
    /// A block hit always resolves here — `Some(.notdef)` when the substitute lacks the
    /// character (a CFF substitute without the named glyph composes it from base and
    /// accent where both exist, as the Unicode route does) — never the raw glyph index,
    /// which in another font's order is an unrelated glyph. `None` outside the blocks.
    fn mac_block_glyph(&self, face: MacFace, gid: GlyphId) -> Option<GlyphId> {
        let ch = face.unicode(gid.to_u32())?;
        let glyph = match &self.font_type {
            FontType::OpenType(t) => t.font_ref().charmap().map(ch),
            FontType::Cff(c) if !c.is_cid() => glyph_names::get_reverse(ch)
                .and_then(|name| c.glyph_index_by_name(name))
                .or_else(|| {
                    let name = glyph_names::get_reverse(ch)?;
                    composite_id(u32::from(ch), name, |n| c.glyph_index_by_name(n))
                })
                .or_else(|| c.glyph_index_by_name(&format!("uni{:04X}", u32::from(ch)))),
            // A CID-keyed CFF substitute (or a Type1) is reached by its own CID lookup
            // below; declining here leaves that path intact instead of forcing .notdef.
            _ => return None,
        };
        Some(glyph.unwrap_or(GlyphId::NOTDEF))
    }

    /// The CID of a code, looked up at the code's own length (Craft patch, unmapped codes).
    fn code_to_cid(&self, code: CharCode) -> Option<u32> {
        self.encoding.lookup_cid_code(code.value, code.len)
    }

    pub(crate) fn outline_glyph(&self, glyph: GlyphId, code: CharCode) -> BezPath {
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

        if let Some(expected_width) = self.outline_width(code)
            && let FontType::OpenType(t) = &self.font_type
            && let Some(actual_width) = t.glyph_metrics().advance_width(glyph)
        {
            return stretch_glyph(path, expected_width, actual_width);
        }

        path
    }

    /// Craft patch (outline widths): the width given for `code`, to which its glyph in an OpenType
    /// substitute is stretched. The glyphs of other programs keep their own width.
    pub(crate) fn outline_width(&self, code: CharCode) -> Option<f32> {
        if !self.fallback || !matches!(self.font_type, FontType::OpenType(_)) {
            return None;
        }

        // Only use an expected width if there is an explicit /W array,
        // not the default width, as it leads to weird results from my testing.
        self.widths.get(&self.code_to_cid(code)?).copied()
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

    pub(crate) fn code_advance(&self, code: CharCode) -> Vec2 {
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
    pub(crate) fn code_horizontal_width(&self, code: CharCode) -> f32 {
        self.horizontal_width(self.code_to_cid(code).unwrap_or(0))
    }

    fn horizontal_width(&self, cid: u32) -> f32 {
        self.widths.get(&cid).copied().unwrap_or(self.dw)
    }

    pub(crate) fn is_horizontal(&self) -> bool {
        self.horizontal
    }

    pub(crate) fn read_code(&self, bytes: &[u8], offset: usize) -> CharCode {
        let codes = || {
            (1_u8..=4).zip(&bytes[offset..]).scan(0_u32, |value, (len, byte)| {
                *value = (*value << 8) | u32::from(*byte);
                Some(CharCode { value: *value, len })
            })
        };

        // Craft patch (unmapped codes): a code of the codespace that has no CID takes all its
        // bytes and draws .notdef (ISO 32000-2 §9.7.6.3). Read one byte on, its other bytes joined
        // the next code, so the text after it became other characters.
        codes()
            .find(|code| self.code_to_cid(*code).is_some())
            .or_else(|| codes().find(|code| self.encoding.in_codespace(code.value, code.len)))
            .unwrap_or(CharCode { value: 0, len: 1 })
    }

    pub(crate) fn origin_displacement(&self, code: CharCode) -> Vec2 {
        let cid = self.code_to_cid(code).unwrap_or(0);

        if self.is_horizontal() {
            Vec2::default()
        } else if let Some([_, v1, v2]) = self.widths2.get(&cid) {
            Vec2::new(-*v1 as f64, -*v2 as f64)
        } else {
            Vec2::new(-self.horizontal_width(cid) as f64 / 2.0, -self.dw2.0 as f64)
        }
    }

    /// The text a character code stands for, or `None` when the font gives none (or, for an
    /// identity `/ToUnicode` name, when the code is a control or a lone surrogate).
    pub(crate) fn char_code_to_unicode(&self, code: CharCode) -> Option<BfString> {
        if self.identity_to_unicode {
            // Controls and lone surrogates are not text. The same rule builds the editing
            // map, `identity_to_unicode` in crates/fonts/src/pdf.rs: keep both alike.
            return char::from_u32(code.value)
                .filter(|c| !c.is_control())
                .map(BfString::Char);
        }
        if let Some(s) = self.to_unicode_text(code, self.code_to_cid(code).unwrap_or(0)) {
            return Some(s);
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

        let data = descriptor
            .get::<Stream<'_>>(FONT_FILE2)
            .or_else(|| descriptor.get::<Stream<'_>>(FONT_FILE3))
            // See PDFBOX-2599. Apparently, Acrobat accepts this as well.
            .or_else(|| descriptor.get::<Stream<'_>>(FONT_FILE))?
            .decoded()
            .ok()?;

        let data = Arc::new(data.into_owned());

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

            // Craft patch (used CMaps): bytes after the entry of CID 65535 belong to no CID.
            for (cid, gid) in (0..=u16::MAX).zip(decoded.chunks_exact(2)) {
                let gid = GlyphId::new(u16::from_be_bytes([gid[0], gid[1]]) as u32);

                forward.insert(cid, gid);
                inverse.insert(gid, cid);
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

/// PdfCraft patch (mac-order routes): which Mac-order face `name`, a `/BaseFont` without its
/// subset tag, names, among the faces of Arial and Times New Roman as exporters name them:
/// `ArialMT`, `Arial-BoldMT`, `Arial-ItalicMT`, `Arial-BoldItalicMT`, the `Arial,`/`Arial-`
/// comma and hyphen forms, `ArialBlack,Bold` and `Arial-Black`, `TimesNewRomanPSMT`, and so
/// on. All of them number their first 258 glyphs in the standard Macintosh order — Arial
/// Black included: issue5801's `ArialBlack,Bold` codes decode exactly under that order
/// (#9371). Arial Narrow, Arial Unicode MS, Arial Rounded and Times (non-NewRoman) are other
/// fonts, numbered their own way. Letter case doesn't matter, `MT` included.
fn mac_face(name: &str) -> Option<MacFace> {
    let (family, style) = name.split_once([',', '-', ' ']).unwrap_or((name, ""));
    let style: String = style
        .chars()
        .filter(|c| !matches!(c, ',' | '-' | ' '))
        .collect();
    let family = without_mt(family);
    let style = without_mt(&style);
    let styled = |face: MacFace| {
        ["", "Regular", "Bold", "Italic", "BoldItalic"]
            .iter()
            .any(|s| style.eq_ignore_ascii_case(s))
            .then_some(face)
    };
    if family.eq_ignore_ascii_case("Arial") {
        // `Arial-Black`, `Arial-BlackBold`, `Arial-Black-Bold`: the Black weight of Arial.
        let black = style.get(..5).is_some_and(|prefix| prefix.eq_ignore_ascii_case("Black"))
            && style
                .get(5..)
                .is_some_and(|rest| ["", "Bold", "Italic", "BoldItalic"].iter().any(|s| rest.eq_ignore_ascii_case(s)));
        if black {
            Some(MacFace::ArialBlack)
        } else {
            styled(MacFace::Arial)
        }
    } else if family.eq_ignore_ascii_case("ArialBlack") {
        styled(MacFace::ArialBlack)
    } else if family.eq_ignore_ascii_case("TimesNewRoman") || family.eq_ignore_ascii_case("TimesNewRomanPS") {
        styled(MacFace::TimesRoman)
    } else {
        None
    }
}

/// PdfCraft patch (mac-order routes): a Mac-order face whose author's glyph indexes the
/// substitute must reproduce. The above-258 blocks are only those verified from the public
/// pdf.js test files themselves (issue2840's `/ToUnicode` for Cyrillic, issue5801's decoded
/// lines for ą/Ś); Arial's full order is not reproduced here.
#[derive(Clone, Copy, Debug, PartialEq)]
enum MacFace {
    Arial,
    ArialBlack,
    TimesRoman,
}

impl MacFace {
    /// The character an author glyph index above the standard 258 draws, where verified.
    fn unicode(self, gid: u32) -> Option<char> {
        match self {
            // ą and Ś: issue5801's own lines ("piątek", "Śr"), the ArialBlack file.
            Self::Arial | Self::ArialBlack if gid == 264 => Some('\u{0105}'),
            Self::Arial | Self::ArialBlack if gid == 291 => Some('\u{015A}'),
            // Cyrillic А–я: issue2840's /ToUnicode (Arial Bold) and issue19550's codes
            // (Arial) agree on one sequential block; the slots its map omits interpolate
            // on the same sequence with no exception among the 61 present.
            Self::Arial if (570..=633).contains(&gid) => char::from_u32(0x410 + (gid - 570)),
            _ => None,
        }
    }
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

    /// PdfCraft patch (mac-order routes) test: the face spellings exporters write, and the
    /// near-miss families that are not Mac-ordered.
    #[test]
    fn mac_face_names_the_faces_it_reads_in_mac_order() {
        use super::{MacFace, mac_face};

        for name in ["Arial", "ArialMT", "Arial-Regular", "Arial,Bold", "Arial-ItalicMT", "Arial-BoldItalic", "arialmt", "Arial-Boldmt"] {
            assert_eq!(mac_face(name), Some(MacFace::Arial), "{name}");
        }
        for name in ["ArialBlack", "ArialBlack,Bold", "ArialBlackMT", "ArialBlack-BoldMT", "Arial-Black", "Arial-BlackBold", "Arial-Black-Bold"] {
            assert_eq!(mac_face(name), Some(MacFace::ArialBlack), "{name}");
        }
        for name in ["TimesNewRoman", "TimesNewRomanPSMT", "TimesNewRomanPS-BoldMT", "TimesNewRoman,BoldItalic"] {
            assert_eq!(mac_face(name), Some(MacFace::TimesRoman), "{name}");
        }
        for name in ["ArialNarrow", "ArialNarrow-Bold", "ArialUnicodeMS", "ArialRoundedMTBold", "TimesNewRomanMTStd", "Times-Bold", "Times-Black", "CourierNew", "Helvetica"] {
            assert_eq!(mac_face(name), None, "{name}");
        }
        // Above-258 blocks: only the verified ranges resolve.
        assert_eq!(MacFace::Arial.unicode(570), Some('\u{0410}'));
        assert_eq!(MacFace::Arial.unicode(633), Some('\u{044F}'));
        assert_eq!(MacFace::Arial.unicode(569), None);
        assert_eq!(MacFace::ArialBlack.unicode(570), None);
        assert_eq!(MacFace::Arial.unicode(264), Some('\u{0105}'));
        assert_eq!(MacFace::ArialBlack.unicode(291), Some('\u{015A}'));
        assert_eq!(MacFace::TimesRoman.unicode(570), None);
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

#[cfg(test)]
mod query_tests {
    use super::*;
    use crate::font::standard_font::StandardFont;
    use hayro_syntax::Pdf;
    use hayro_syntax::object::ObjectIdentifier;
    use std::sync::Mutex;

    enum Asked {
        Standard(StandardFont),
        Fallback(FallbackFontQuery),
    }

    /// What the resolver is asked for a non-embedded Type 0 `ArialMT` whose descendant is
    /// `subtype`, of the collection `registry`-`ordering`, with a descriptor that calls it serif
    /// (flags 42, as AutoCAD writes).
    fn asked(subtype: &str, registry: &str, ordering: &str) -> Asked {
        let pdf = format!(
            "%PDF-1.7\n1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj\n\
             2 0 obj << /Type /Pages /Kids [3 0 R] /Count 1 >> endobj\n\
             3 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 10 10] >> endobj\n\
             5 0 obj << /Type /Font /Subtype /Type0 /BaseFont /ArialMT /Encoding /Identity-H /DescendantFonts [6 0 R] >> endobj\n\
             6 0 obj << /Type /Font /Subtype /{subtype} /BaseFont /ArialMT /CIDSystemInfo << /Registry ({registry}) /Ordering ({ordering}) /Supplement 0 >> /FontDescriptor 7 0 R >> endobj\n\
             7 0 obj << /Type /FontDescriptor /FontName /ArialMT /Flags 42 >> endobj\n\
             trailer << /Root 1 0 R >>\n%%EOF\n"
        );
        let pdf = Pdf::new(pdf.into_bytes()).unwrap();
        let dict = pdf.xref().get::<Dict<'_>>(ObjectIdentifier::new(5, 0)).unwrap();
        let seen = Arc::new(Mutex::new(None));
        let record = Arc::clone(&seen);
        let resolver: FontResolverFn = Arc::new(move |query| {
            *record.lock().unwrap() = Some(match query {
                FontQuery::Standard(s) => Asked::Standard(*s),
                FontQuery::Fallback(f) => Asked::Fallback(f.clone()),
            });
            None
        });
        let cmaps: CMapResolverFn = Arc::new(|_| None);
        let _ = Type0Font::new(&dict, &resolver, &cmaps);
        seen.lock().unwrap().take().expect("the resolver was asked")
    }

    /// #6340: a TrueType CID font of no Adobe collection numbers its CIDs by the glyphs of the
    /// font it names, so the resolver is asked for that font by name, with the standard font
    /// the name stands for as what it falls back to: Helvetica for Arial, though the descriptor
    /// calls it serif.
    #[test]
    fn a_truetype_cid_font_of_no_adobe_collection_is_asked_for_by_name() {
        for (registry, ordering) in [("PDFAUTOCAD", "Indentity0"), ("Adobe", "Identity")] {
            let Asked::Fallback(query) = asked("CIDFontType2", registry, ordering) else {
                panic!("{registry}-{ordering}: asked for a standard font");
            };
            assert_eq!(query.post_script_name.as_deref(), Some("ArialMT"));
            assert!(query.character_collection.is_some(), "{registry}-{ordering}");
            assert!(matches!(query.pick_standard_font(), StandardFont::Helvetica), "{registry}-{ordering}");
        }
        // An Adobe collection's CIDs are its own, not the named font's glyphs; a CFF CID font's
        // are mapped by its charset. Both keep the standard font.
        for (subtype, registry, ordering) in [("CIDFontType2", "Adobe", "Japan1"), ("CIDFontType0", "PDFAUTOCAD", "Indentity0")] {
            assert!(matches!(asked(subtype, registry, ordering), Asked::Standard(StandardFont::Helvetica)), "{subtype} {registry}-{ordering}");
        }
    }
}
