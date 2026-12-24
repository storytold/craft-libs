//! Structural checks for a standalone authored font without changing the system font inventory.

use std::borrow::Cow;
use std::collections::BTreeSet;

use craft_font_cmap::CharacterMap;
use skrifa::raw::ps::cff::CffFontRef;
use skrifa::raw::tables::cmap::{Cmap, CmapSubtable, DefaultUvs, NonDefaultUvs, PlatformId, SequentialMapGroup, SubHeader};
use skrifa::raw::tables::glyf::{CompositeGlyphFlags, Glyph};
use skrifa::raw::tables::name::{Encoding, Name, NameRecord};
use skrifa::raw::types::{BigEndian, Version16Dot16};
use skrifa::raw::{FontData, FontRead, TableProvider, tables::compute_checksum};
use skrifa::string::{LocalizedString, StringId};
use skrifa::{FontRef, GlyphId, Tag};

use crate::{MAX_FILE_BYTES, Woff2DecodeError, WoffDecodeError, decode_woff, decode_woff2};

const TRUE_TYPE: [u8; 4] = 0x0001_0000u32.to_be_bytes();
const CFF: [u8; 4] = *b"OTTO";
const WOFF: [u8; 4] = *b"wOFF";
const WOFF2: [u8; 4] = *b"wOF2";
const COLLECTION: [u8; 4] = *b"ttcf";
const HEAD: Tag = Tag::new(b"head");
const GLYF: Tag = Tag::new(b"glyf");
const LOCA: Tag = Tag::new(b"loca");
const CMAP: Tag = Tag::new(b"cmap");
const HMTX: Tag = Tag::new(b"hmtx");
const HHEA: Tag = Tag::new(b"hhea");
const NAME: Tag = Tag::new(b"name");
const MAXP: Tag = Tag::new(b"maxp");
const SFNT_CHECKSUM: u32 = 0xb1b0_afba;
const MAX_INSPECTION_NAME: usize = 256;
const MAX_INSPECTION_MAPPINGS: usize = 1 << 17;

/// Container identified by the binary signature.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum FontBinaryFormat {
    /// A standalone SFNT with TrueType outlines.
    TrueType,
    /// A standalone SFNT with CFF or CFF2 outlines.
    OpenTypeCff,
    /// A WOFF 1.0 wrapper.
    Woff,
    /// A WOFF 2.0 wrapper.
    Woff2,
}

impl FontBinaryFormat {
    /// The conventional file extension for the detected format, without a dot.
    pub const fn extension(self) -> &'static str {
        match self {
            Self::TrueType => "ttf",
            Self::OpenTypeCff => "otf",
            Self::Woff => "woff",
            Self::Woff2 => "woff2",
        }
    }
}

/// Result of checking the directory, required tables and checksums of one font.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct FontPreflight {
    /// The original container format.
    pub format: FontBinaryFormat,
    /// How many SFNT table records the font contains.
    pub tables: usize,
    /// The glyph count declared by the maximum profile table.
    pub glyphs: u16,
}

/// A nominal Unicode mapping and its default horizontal advance in font units.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct FontMapping {
    pub character: char,
    pub glyph: u16,
    pub advance: u16,
}

/// Details of a structurally checked standalone font, without installing it.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct FontInspection {
    pub preflight: FontPreflight,
    /// The decoded standalone format: TrueType or OpenType CFF, including inside WOFF/WOFF2.
    pub sfnt_format: FontBinaryFormat,
    /// English or first available typographic family name, falling back to the legacy family.
    pub family: Option<String>,
    /// English or first available typographic subfamily, falling back to the legacy subfamily.
    pub style: Option<String>,
    pub postscript_name: Option<String>,
    /// A name was omitted, or replaced by one in another language or the legacy name, because it was too long to
    /// compare reliably, damaged, or stored in an encoding the reader does not decode.
    pub names_partial: bool,
    pub units_per_em: u16,
    /// The text reader's nominal Unicode mappings, at most 131,072. Unmapped glyphs and variation
    /// sequences are outside this list. A font with only a Mac Roman map lists the characters of its
    /// codes. Symbol-only fonts have no Unicode mappings here.
    pub mappings: Vec<FontMapping>,
    /// The font has no supported character map, has a further Unicode map in an unsupported format, or maps
    /// an invalid scalar, or the mapping limit was reached. Absence from a partial mapping list is inconclusive.
    pub coverage_partial: bool,
    /// Feature tags reported by the shared OpenType feature reader, sorted and deduplicated.
    pub layout_features: Vec<[u8; 4]>,
    /// The layout feature list could not be completely read. Presence of a feature does not
    /// guarantee that every lookup in it behaves correctly on every platform.
    pub layout_features_partial: bool,
}

/// Why a font did not pass structural preflight.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum FontPreflightError {
    /// The file does not have a supported binary signature.
    #[error("Choose a standalone TTF, OTF, WOFF or WOFF2 font.")]
    UnsupportedFormat,
    /// The binary is a collection, which the preflight does not inspect.
    #[error("Choose a standalone font instead of a font collection.")]
    Collection,
    /// The file exceeds the font store's input size limit.
    #[error("The font exceeds the input size limit.")]
    TooLarge,
    /// The web container could not be decoded.
    #[error(transparent)]
    Woff(#[from] WoffDecodeError),
    /// The web container could not be decoded.
    #[error(transparent)]
    Woff2(#[from] Woff2DecodeError),
    /// The SFNT header or record directory could not be read.
    #[error("The font has an invalid OpenType table directory.")]
    Directory,
    /// A table starts outside the data area, has a bad range, or overlaps another table.
    #[error("The {0} table has an invalid byte range.")]
    TableRange(Tag),
    /// An OpenType table needed to render the font is missing.
    #[error("The font is missing the required {0} table.")]
    MissingTable(Tag),
    /// An OpenType table's required header could not be read.
    #[error("The {0} table has invalid data.")]
    TableData(Tag),
    /// A table's contents do not match the checksum in its record.
    #[error("The {0} table has an invalid checksum.")]
    TableChecksum(Tag),
    /// The checksum adjustment does not match the standalone SFNT.
    #[error("The font has an invalid overall checksum.")]
    FontChecksum,
}

/// Checks one standalone font. Web fonts are decoded with their bounded format readers before
/// the SFNT structure is checked. The result does not guarantee platform compatibility.
pub fn preflight_font(bytes: &[u8]) -> Result<FontPreflight, FontPreflightError> {
    let (format, sfnt) = decode_font(bytes)?;
    check_sfnt(&sfnt, format)
}

/// Reopens an authored font and reports its names, nominal Unicode coverage, default advances and
/// layout feature tags. Web fonts are decoded only once. Structural errors use the same result
/// as [`preflight_font`]; inspection limits leave explicit partial flags rather than claiming a
/// complete result.
pub fn inspect_font(bytes: &[u8]) -> Result<FontInspection, FontPreflightError> {
    use FontPreflightError::{Directory, TableData};

    let (format, sfnt) = decode_font(bytes)?;
    let preflight = check_sfnt(&sfnt, format)?;
    let sfnt_format = if sfnt.starts_with(&TRUE_TYPE) { FontBinaryFormat::TrueType } else { FontBinaryFormat::OpenTypeCff };
    let font = FontRef::new(&sfnt).map_err(|_| Directory)?;
    let mut names_partial = false;
    let mut name = |id| inspection_name(&font, id, &mut names_partial);
    let family = name(16).or_else(|| name(1));
    let style = name(17).or_else(|| name(2));
    let postscript_name = name(6);
    let units_per_em = font.head().map_err(|_| TableData(HEAD))?.units_per_em();
    let (mappings, coverage_partial) = nominal_mappings(&font, preflight.glyphs)?;
    let layout = craft_font_info::read_layout_tags(&sfnt, 0).map_err(|_| Directory)?;
    Ok(FontInspection {
        preflight,
        sfnt_format,
        family,
        style,
        postscript_name,
        names_partial,
        units_per_em,
        mappings,
        coverage_partial,
        layout_features: layout.tags,
        layout_features_partial: layout.partial,
    })
}

/// Read the validated nominal mapping and default advance, bounded for a character browser or inspection report.
pub(super) fn nominal_mappings(font: &FontRef<'_>, glyphs: u16) -> Result<(Vec<FontMapping>, bool), FontPreflightError> {
    use FontPreflightError::TableData;

    let hmtx = font.hmtx().map_err(|_| TableData(HMTX))?;
    let metrics = hmtx.h_metrics();
    let charmap = CharacterMap::new(font);
    let cmap = font.cmap().map_err(|_| TableData(CMAP))?;
    let mut coverage_partial = !charmap.has_map() || charmap.is_symbol() || has_unlisted_mappings(&cmap, &charmap);
    let mut mappings = Vec::new();
    if !charmap.is_symbol() {
        // The iterator's limit leaves out the last scalar, U+10FFFF, so it is looked up on its own.
        let last = u32::from(char::MAX);
        let listed = charmap.mappings().take_while(|&(code, _)| code < last);
        for (index, (code, glyph)) in listed.chain(charmap.map(last).map(|glyph| (last, glyph))).enumerate() {
            if index == MAX_INSPECTION_MAPPINGS {
                coverage_partial = true;
                break;
            }
            let Some(character) = char::from_u32(code) else {
                coverage_partial = true;
                continue;
            };
            let glyph = u16::try_from(glyph.to_u32()).map_err(|_| TableData(CMAP))?;
            if glyph >= glyphs {
                return Err(TableData(CMAP));
            }
            let advance = metrics.get(usize::from(glyph)).or_else(|| metrics.last()).ok_or(TableData(HMTX))?.advance();
            mappings.push(FontMapping { character, glyph, advance });
        }
    }
    Ok((mappings, coverage_partial))
}

/// Whether a Unicode subtable holds mappings that [`CharacterMap::mappings`] leaves out: the subtable has
/// a format the text reader does not support, or the reader's own map goes past the last Unicode scalar.
fn has_unlisted_mappings(cmap: &Cmap<'_>, charmap: &CharacterMap<'_>) -> bool {
    // Encodings can share a subtable. Distinct ones have disjoint payloads, so each group is visited once.
    let mut seen = BTreeSet::new();
    cmap.encoding_records().iter().any(|record| {
        let unicode = match record.platform_id() {
            PlatformId::Unicode | PlatformId::ISO => true,
            PlatformId::Windows => matches!(record.encoding_id(), 1 | 10),
            _ => false,
        };
        let subtable = record.subtable(cmap.offset_data());
        // ISO encodings 0 and 2 are ASCII and ISO 8859-1, but the reader takes any ISO map in a format it supports as
        // Unicode. This comes before the subtable counts as visited, since a Unicode record can share it.
        let other_characters = record.platform_id() == PlatformId::ISO
            && matches!(record.encoding_id(), 0 | 2)
            && !matches!(subtable, Ok(CmapSubtable::Format12(_) | CmapSubtable::Format13(_)));
        if !unicode || other_characters || !seen.insert(record.subtable_offset().to_u32()) {
            return false;
        }
        // Groups are in order, and asking the map itself ignores a subtable the reader did not choose.
        let maps_past_unicode =
            |ends: &mut dyn Iterator<Item = u32>| ends.take_while(|&end| end > u32::from(char::MAX)).any(|end| charmap.map(end).is_some());
        match subtable {
            // Format 4 stays within the basic plane, and format 14 has no nominal mappings.
            Ok(CmapSubtable::Format4(_) | CmapSubtable::Format14(_)) => false,
            Ok(CmapSubtable::Format12(table)) => maps_past_unicode(&mut table.groups().iter().rev().map(|group| group.end_char_code())),
            Ok(CmapSubtable::Format13(table)) => maps_past_unicode(&mut table.groups().iter().rev().map(|group| group.end_char_code())),
            _ => true,
        }
    })
}

/// Name `id` in the language order of skrifa's `english_or_first`: en-US, then en, then a string with no language,
/// then the first one. Damaged records and those in an encoding the reader cannot decode are passed over. `partial` is
/// set when that leaves no name or one in another language, or when the name is too long to report.
pub(super) fn inspection_name(font: &FontRef<'_>, id: u16, partial: &mut bool) -> Option<String> {
    let table = font.name().ok()?;
    // The record the language order picks, and the one it picks among the readable ones.
    let mut preferred: Option<(u8, LocalizedString<'_>)> = None;
    let mut best: Option<(u8, LocalizedString<'_>)> = None;
    let mut unreadable = false;
    for record in table.name_record().iter().filter(|record| record.name_id() == StringId::new(id)) {
        let string = LocalizedString::new(&table, record);
        let rank = match string.language() {
            Some("en-US") => 3,
            Some("en") => 2,
            None => 1,
            Some(_) => 0,
        };
        // An empty string is blank in every encoding.
        let readable = record.length() == 0 || (encoding(record) != Encoding::Unknown && !is_malformed_utf16(&table, record));
        unreadable |= !readable;
        if preferred.as_ref().is_none_or(|(best, _)| rank > *best) {
            preferred = Some((rank, string.clone()));
        }
        if readable && best.as_ref().is_none_or(|(best, _)| rank > *best) {
            best = Some((rank, string));
        }
    }
    let (_, preferred) = preferred?;
    *partial |= best.as_ref().is_none_or(|(_, name)| !same_language(preferred.language(), name.language()));
    let (_, name) = best?;
    let mut chars = name.chars();
    let text: String = chars.by_ref().take(MAX_INSPECTION_NAME).collect();
    if chars.next().is_some() {
        *partial = true;
        return None;
    }
    if text.trim().is_empty() {
        *partial |= unreadable;
        return None;
    }
    Some(text)
}

/// Whether two language tags are equal, or one is the other with more subtags: a Macintosh record says "ja" where a
/// Windows record says "ja-JP".
fn same_language(a: Option<&str>, b: Option<&str>) -> bool {
    let (Some(a), Some(b)) = (a, b) else { return a == b };
    a.split('-').zip(b.split('-')).all(|(a, b)| a.eq_ignore_ascii_case(b))
}

fn encoding(record: &NameRecord) -> Encoding {
    Encoding::new(record.platform_id(), record.encoding_id())
}

/// Whether a UTF-16 name has an odd length or an unpaired surrogate. The reader drops the odd byte, and decodes the
/// surrogate as U+FFFD, which a valid name can also hold. Characters past the first one over the name limit are not
/// checked, which bounds the work when many records share a long string.
fn is_malformed_utf16(table: &Name<'_>, record: &NameRecord) -> bool {
    if encoding(record) != Encoding::Utf16Be {
        return false;
    }
    let start = record.string_offset().to_u32() as usize;
    let string = table.string_data().read_array::<BigEndian<u16>>(start..start + usize::from(record.length()));
    string.map_or(true, |units| {
        char::decode_utf16(units.iter().map(|unit| unit.get())).take(MAX_INSPECTION_NAME + 1).any(|character| character.is_err())
    })
}

fn decode_font(bytes: &[u8]) -> Result<(FontBinaryFormat, Cow<'_, [u8]>), FontPreflightError> {
    use FontPreflightError::{Collection, TooLarge, UnsupportedFormat};

    if bytes.len() as u64 > MAX_FILE_BYTES {
        return Err(TooLarge);
    }
    let signature = bytes.first_chunk::<4>().ok_or(UnsupportedFormat)?;
    let (format, sfnt) = match *signature {
        TRUE_TYPE => (FontBinaryFormat::TrueType, Cow::Borrowed(bytes)),
        CFF => (FontBinaryFormat::OpenTypeCff, Cow::Borrowed(bytes)),
        WOFF => (FontBinaryFormat::Woff, Cow::Owned(decode_woff(bytes, MAX_FILE_BYTES as usize)?)),
        WOFF2 => (FontBinaryFormat::Woff2, Cow::Owned(decode_woff2(bytes)?)),
        COLLECTION => return Err(Collection),
        _ => return Err(UnsupportedFormat),
    };
    Ok((format, sfnt))
}

/// Check the standalone SFNT directory without requiring checksums or outline tables.
pub(super) fn check_standalone_directory(font: &FontRef<'_>, bytes_len: usize) -> Result<(), FontPreflightError> {
    use FontPreflightError::{Directory, TableRange};

    let directory = font.table_directory();
    let records = directory.table_records();
    if records.is_empty() || records.windows(2).any(|pair| pair[0].tag() >= pair[1].tag()) {
        return Err(Directory);
    }
    let data_start = directory.table_records_byte_range().end;
    let mut ranges = Vec::with_capacity(records.len());
    for record in records {
        let tag = record.tag();
        let start = record.offset() as usize;
        let end = start.checked_add(record.length() as usize).ok_or(TableRange(tag))?;
        if start < data_start || !start.is_multiple_of(4) || end > bytes_len {
            return Err(TableRange(tag));
        }
        if start != end {
            ranges.push((start, end, tag));
        }
    }
    ranges.sort_unstable_by_key(|range| range.0);
    for pair in ranges.windows(2) {
        if pair[1].0 < pair[0].1 {
            return Err(TableRange(pair[1].2));
        }
    }
    Ok(())
}

fn check_sfnt(bytes: &[u8], format: FontBinaryFormat) -> Result<FontPreflight, FontPreflightError> {
    use FontPreflightError::{Collection, Directory, FontChecksum, MissingTable, TableChecksum, TableData};

    if bytes.starts_with(&COLLECTION) {
        return Err(Collection);
    }
    let font = FontRef::new(bytes).map_err(|_| Directory)?;
    check_standalone_directory(&font, bytes.len())?;
    let directory = font.table_directory();
    let records = directory.table_records();

    for record in records {
        let tag = record.tag();
        let start = record.offset() as usize;
        let table = &bytes[start..start + record.length() as usize];
        let checksum = if tag == HEAD {
            let after_adjustment = table.get(12..).ok_or(Directory)?;
            compute_checksum(&table[..8]).wrapping_add(compute_checksum(after_adjustment))
        } else {
            compute_checksum(table)
        };
        if checksum != record.checksum() {
            return Err(TableChecksum(tag));
        }
    }

    let has = |tag| font.table_data(tag).is_some();
    for name in [b"cmap", b"head", b"hhea", b"hmtx", b"maxp", b"name", b"OS/2", b"post"] {
        let tag = Tag::new(name);
        if !has(tag) {
            return Err(MissingTable(tag));
        }
    }
    if compute_checksum(bytes) != SFNT_CHECKSUM {
        return Err(FontChecksum);
    }
    let head = font.head().map_err(|_| TableData(HEAD))?;
    if head.magic_number() != 0x5f0f_3cf5 || !(16..=16_384).contains(&head.units_per_em()) {
        return Err(TableData(HEAD));
    }
    if font.os2().is_err() {
        return Err(TableData(Tag::new(b"OS/2")));
    }
    if font.post().is_err() {
        return Err(TableData(Tag::new(b"post")));
    }
    let maxp = font.maxp().map_err(|_| TableData(MAXP))?;
    // Use the decoded SFNT's outline flavor, including for web-font containers.
    let (maxp_version, maxp_length) =
        if bytes.starts_with(&TRUE_TYPE) { (Version16Dot16::VERSION_1_0, 32) } else { (Version16Dot16::VERSION_0_5, 6) };
    let glyphs = maxp.num_glyphs();
    if maxp.version() != maxp_version || maxp.offset_data().len() < maxp_length || glyphs == 0 {
        return Err(TableData(MAXP));
    }
    check_required_records(&font, glyphs)?;
    if bytes.starts_with(&TRUE_TYPE) {
        check_true_type_outlines(&font, head.index_to_loc_format(), glyphs)?;
    } else if bytes.starts_with(&CFF) {
        check_cff_outlines(&font, glyphs)?;
    } else {
        return Err(Directory);
    }
    Ok(FontPreflight { format, tables: records.len(), glyphs })
}

fn check_required_records(font: &FontRef<'_>, glyphs: u16) -> Result<(), FontPreflightError> {
    use FontPreflightError::TableData;

    check_cmap_records(font, glyphs)?;
    let name = font.name().map_err(|_| TableData(NAME))?;
    if name.version() > 1 || name.count() == 0 || name.name_record().len() != usize::from(name.count()) {
        return Err(TableData(NAME));
    }
    let records_end = if name.version() == 1 {
        let count = name.lang_tag_count().ok_or(TableData(NAME))?;
        let tags = name.lang_tag_record().unwrap_or_default();
        if tags.len() != usize::from(count) || tags.iter().any(|row| row.lang_tag(name.string_data()).is_err()) {
            return Err(TableData(NAME));
        }
        name.lang_tag_record_byte_range().end
    } else {
        name.name_record_byte_range().end
    };
    let storage = usize::from(name.storage_offset());
    if storage < records_end || storage > name.offset_data().len() || name.name_record().iter().any(|row| row.string(name.string_data()).is_err()) {
        return Err(TableData(NAME));
    }

    check_horizontal_metrics(font, glyphs)
}

pub(super) fn check_horizontal_metrics(font: &FontRef<'_>, glyphs: u16) -> Result<(), FontPreflightError> {
    use FontPreflightError::TableData;
    let h_metrics = font.hhea().map_err(|_| TableData(HHEA))?.number_of_h_metrics();
    if h_metrics == 0 || h_metrics > glyphs {
        return Err(TableData(HHEA));
    }
    let hmtx = font.hmtx().map_err(|_| TableData(HMTX))?;
    if hmtx.h_metrics().len() != usize::from(h_metrics) || hmtx.left_side_bearings().len() != usize::from(glyphs - h_metrics) {
        return Err(TableData(HMTX));
    }
    Ok(())
}

/// Validate disjoint cmap subtables before the bounded Unicode enumeration; checks shared subtables just once.
pub(super) fn check_cmap_records(font: &FontRef<'_>, glyphs: u16) -> Result<(), FontPreflightError> {
    use FontPreflightError::TableData;

    let cmap = font.cmap().map_err(|_| TableData(CMAP))?;
    let encodings = cmap.encoding_records();
    if encodings.is_empty() || encodings.len() != usize::from(cmap.num_tables()) {
        return Err(TableData(CMAP));
    }
    let offsets: BTreeSet<_> = encodings.iter().map(|row| row.subtable_offset().to_u32() as usize).collect();
    let data = cmap.offset_data();
    let records_end = cmap.encoding_records_byte_range().end;
    let mut offsets = offsets.into_iter().peekable();
    while let Some(start) = offsets.next() {
        let end = offsets.peek().copied().unwrap_or(data.len());
        if start < records_end {
            return Err(TableData(CMAP));
        }
        check_cmap_subtable(data.slice(start..end).ok_or(TableData(CMAP))?, glyphs)?;
    }
    Ok(())
}

fn check_cmap_subtable(data: FontData<'_>, glyphs: u16) -> Result<(), FontPreflightError> {
    use FontPreflightError::TableData;

    let subtable = CmapSubtable::read(data).map_err(|_| TableData(CMAP))?;
    let length = match &subtable {
        CmapSubtable::Format0(table) => u32::from(table.length()),
        CmapSubtable::Format2(table) => u32::from(table.length()),
        CmapSubtable::Format4(table) => u32::from(table.length()),
        CmapSubtable::Format6(table) => u32::from(table.length()),
        CmapSubtable::Format8(table) => table.length(),
        CmapSubtable::Format10(table) => table.length(),
        CmapSubtable::Format12(table) => table.length(),
        CmapSubtable::Format13(table) => table.length(),
        CmapSubtable::Format14(table) => table.length(),
    };
    let length = usize::try_from(length).map_err(|_| TableData(CMAP))?;
    let data = subtable.offset_data().slice(..length).ok_or(TableData(CMAP))?;
    // Encoding offsets are relative to cmap; arrays must fit the declared subtable.
    let bounded = CmapSubtable::read(data).map_err(|_| TableData(CMAP))?;
    let complete = match bounded {
        CmapSubtable::Format0(table) => table.glyph_id_array().len() == 256 && table.glyph_id_array().iter().all(|&id| u16::from(id) < glyphs),
        CmapSubtable::Format2(table) => {
            let keys = table.sub_header_keys();
            if !length.is_multiple_of(2) || keys.iter().any(|key| !key.get().is_multiple_of(8)) {
                return Err(TableData(CMAP));
            }
            let start = table.sub_header_keys_byte_range().end;
            let referenced: BTreeSet<_> = keys.iter().map(|key| usize::from(key.get() / 8)).collect();
            let count = referenced.last().copied().unwrap_or(0) + 1;
            let glyph_start = start + count * 8;
            let headers = data.read_array::<SubHeader>(start..glyph_start).map_err(|_| TableData(CMAP))?;
            for (index, header) in headers.iter().enumerate() {
                let count = usize::from(header.entry_count());
                if count != 0 {
                    let offset = usize::from(header.id_range_offset());
                    let first = start + index * 8 + 6 + offset;
                    if usize::from(header.first_code()) + count > 256
                        || !offset.is_multiple_of(2)
                        || first < glyph_start
                        || first + count * 2 > length
                    {
                        return Err(TableData(CMAP));
                    }
                    // The 256 high-byte keys bound the number of reachable subheaders.
                    // Validate each such array once, even if several keys name it.
                    if referenced.contains(&index) {
                        let ids = data.read_array::<BigEndian<u16>>(first..first + count * 2).map_err(|_| TableData(CMAP))?;
                        if ids.iter().any(|id| id.get() != 0 && id.get().wrapping_add_signed(header.id_delta()) >= glyphs) {
                            return Err(TableData(CMAP));
                        }
                    }
                }
            }
            true
        }
        CmapSubtable::Format4(table) => {
            let count_x2 = table.seg_count_x2();
            let count = usize::from(count_x2 / 2);
            if count == 0
                || !count_x2.is_multiple_of(2)
                || !length.is_multiple_of(2)
                || table.end_code().len() != count
                || table.start_code().len() != count
                || table.id_delta().len() != count
                || table.id_range_offsets().len() != count
            {
                return Err(TableData(CMAP));
            }
            let starts = table.start_code();
            let ends = table.end_code();
            if starts[count - 1].get() != u16::MAX || ends[count - 1].get() != u16::MAX {
                return Err(TableData(CMAP));
            }
            let offsets_start = table.id_range_offsets_byte_range().start;
            let glyph_start = table.glyph_id_array_byte_range().start;
            for (index, offset) in table.id_range_offsets().iter().enumerate() {
                let start = starts[index].get();
                let end = ends[index].get();
                if start > end || index.checked_sub(1).is_some_and(|previous| ends[previous].get() >= start) {
                    return Err(TableData(CMAP));
                }
                let offset = usize::from(offset.get());
                if offset != 0 {
                    let count = usize::from(end - start) + 1;
                    let first = offsets_start + index * 2 + offset;
                    if !offset.is_multiple_of(2) || first < glyph_start || first + count * 2 > length {
                        return Err(TableData(CMAP));
                    }
                }
            }
            table.iter().all(|(_, glyph)| glyph.to_u32() < u32::from(glyphs))
        }
        CmapSubtable::Format6(table) => {
            table.glyph_id_array().len() == usize::from(table.entry_count()) && table.glyph_id_array().iter().all(|id| id.get() < glyphs)
        }
        CmapSubtable::Format8(table) => {
            usize::try_from(table.num_groups()).ok() == Some(table.groups().len()) && sequential_glyphs_fit(table.groups(), glyphs)
        }
        CmapSubtable::Format10(table) => {
            usize::try_from(table.num_chars()).ok() == Some(table.glyph_id_array().len()) && table.glyph_id_array().iter().all(|id| id.get() < glyphs)
        }
        CmapSubtable::Format12(table) => {
            usize::try_from(table.num_groups()).ok() == Some(table.groups().len()) && sequential_glyphs_fit(table.groups(), glyphs)
        }
        CmapSubtable::Format13(table) => {
            usize::try_from(table.num_groups()).ok() == Some(table.groups().len())
                && table.groups().windows(2).all(|pair| pair[0].end_char_code() < pair[1].start_char_code())
                && table.groups().iter().all(|group| group.start_char_code() <= group.end_char_code() && group.glyph_id() < u32::from(glyphs))
        }
        CmapSubtable::Format14(table) => {
            let selectors = table.var_selector();
            if usize::try_from(table.num_var_selector_records()).ok() != Some(selectors.len())
                || selectors.windows(2).any(|pair| pair[0].var_selector().to_u32() >= pair[1].var_selector().to_u32())
            {
                return Err(TableData(CMAP));
            }
            let index_end = table.var_selector_byte_range().end;
            let mut ranges = Vec::new();
            for record in selectors {
                let default_start = record.default_uvs_offset().offset().to_u32() as usize;
                let non_default_start = record.non_default_uvs_offset().offset().to_u32() as usize;
                if [default_start, non_default_start].into_iter().any(|start| start != 0 && start < index_end) {
                    return Err(TableData(CMAP));
                }
                if let Some(uvs) = record.default_uvs(data) {
                    let uvs = uvs.map_err(|_| TableData(CMAP))?;
                    if usize::try_from(uvs.num_unicode_value_ranges()).ok() != Some(uvs.ranges().len()) {
                        return Err(TableData(CMAP));
                    }
                    ranges.push((default_start, default_start + uvs.ranges_byte_range().end, true));
                }
                if let Some(uvs) = record.non_default_uvs(data) {
                    let uvs = uvs.map_err(|_| TableData(CMAP))?;
                    if usize::try_from(uvs.num_uvs_mappings()).ok() != Some(uvs.uvs_mapping().len()) {
                        return Err(TableData(CMAP));
                    }
                    ranges.push((non_default_start, non_default_start + uvs.uvs_mapping_byte_range().end, false));
                }
            }
            // Records can share one payload. A distinct payload cannot fill a short array's tail.
            ranges.sort_unstable();
            ranges.dedup();
            if ranges.windows(2).any(|pair| pair[0].1 > pair[1].0 && (pair[0].0, pair[0].1) != (pair[1].0, pair[1].1)) {
                return Err(TableData(CMAP));
            }
            for (start, end, is_default) in ranges {
                let data = data.slice(start..end).ok_or(TableData(CMAP))?;
                let valid = if is_default {
                    let uvs = DefaultUvs::read(data).map_err(|_| TableData(CMAP))?;
                    let rows = uvs.ranges();
                    rows.windows(2).all(|pair| {
                        pair[0].start_unicode_value().to_u32() + u32::from(pair[0].additional_count()) < pair[1].start_unicode_value().to_u32()
                    }) && rows.last().is_none_or(|row| row.start_unicode_value().to_u32() + u32::from(row.additional_count()) <= 0xff_ffff)
                } else {
                    let uvs = NonDefaultUvs::read(data).map_err(|_| TableData(CMAP))?;
                    let rows = uvs.uvs_mapping();
                    rows.windows(2).all(|pair| pair[0].unicode_value().to_u32() < pair[1].unicode_value().to_u32())
                        && rows.iter().all(|row| row.glyph_id() < glyphs)
                };
                if !valid {
                    return Err(TableData(CMAP));
                }
            }
            true
        }
    };
    if !complete {
        return Err(TableData(CMAP));
    }
    Ok(())
}

/// A sequential group maps consecutive codes to consecutive glyphs. Check only its upper glyph.
fn sequential_glyphs_fit(groups: &[SequentialMapGroup], glyphs: u16) -> bool {
    groups.windows(2).all(|pair| pair[0].end_char_code() < pair[1].start_char_code())
        && groups.iter().all(|group| {
            group
                .end_char_code()
                .checked_sub(group.start_char_code())
                .and_then(|span| group.start_glyph_id().checked_add(span))
                .is_some_and(|last| last < u32::from(glyphs))
        })
}

fn check_true_type_outlines(font: &FontRef<'_>, location_format: i16, glyphs: u16) -> Result<(), FontPreflightError> {
    use FontPreflightError::{MissingTable, TableData};

    let glyf = font.table_data(GLYF).ok_or(MissingTable(GLYF))?;
    if font.table_data(LOCA).is_none() {
        return Err(MissingTable(LOCA));
    }
    let is_long = match location_format {
        0 => false,
        1 => true,
        _ => return Err(TableData(HEAD)),
    };
    let loca = font.loca(is_long).map_err(|_| TableData(LOCA))?;
    let count = usize::from(glyphs);
    let ends_in_glyf = loca.get_raw(count).is_some_and(|end| end as usize <= glyf.as_bytes().len());
    if loca.len() != count || !loca.all_offsets_are_ascending() || !ends_in_glyf {
        return Err(TableData(LOCA));
    }
    let glyf = font.glyf().map_err(|_| TableData(GLYF))?;
    for index in 0..glyphs {
        let entry = loca.get(GlyphId::new(u32::from(index)), &glyf).ok_or(TableData(GLYF))?;
        match entry.into_glyph() {
            Some(Glyph::Simple(outline)) if outline.instructions_byte_range().end > outline.offset_data().len() => {
                return Err(TableData(GLYF));
            }
            Some(Glyph::Composite(outline)) => {
                let mut last_flags = None;
                let mut has_instructions = false;
                let mut component_bytes = 0;
                for component in outline.components() {
                    if component.glyph.to_u16() >= glyphs {
                        return Err(TableData(GLYF));
                    }
                    let flags = component.flags;
                    has_instructions |= flags.contains(CompositeGlyphFlags::WE_HAVE_INSTRUCTIONS);
                    last_flags = Some(flags);
                    let argument_bytes = if flags.contains(CompositeGlyphFlags::ARG_1_AND_2_ARE_WORDS) { 4 } else { 2 };
                    let transform_bytes = if flags.contains(CompositeGlyphFlags::WE_HAVE_A_SCALE) {
                        2
                    } else if flags.contains(CompositeGlyphFlags::WE_HAVE_AN_X_AND_Y_SCALE) {
                        4
                    } else if flags.contains(CompositeGlyphFlags::WE_HAVE_A_TWO_BY_TWO) {
                        8
                    } else {
                        0
                    };
                    // The flags and glyph ID take two bytes each.
                    component_bytes += 4 + argument_bytes + transform_bytes;
                }
                let flags = last_flags.ok_or(TableData(GLYF))?;
                if flags.contains(CompositeGlyphFlags::MORE_COMPONENTS) {
                    return Err(TableData(GLYF));
                }
                // A flag on any component declares an instruction block after the last record.
                if has_instructions {
                    let tail = FontData::new(outline.component_data()).split_off(component_bytes).ok_or(TableData(GLYF))?;
                    let length = usize::from(tail.read_at::<u16>(0).map_err(|_| TableData(GLYF))?);
                    tail.read_array::<u8>(2..2 + length).map_err(|_| TableData(GLYF))?;
                }
            }
            _ => {}
        }
    }
    Ok(())
}

fn check_cff_outlines(font: &FontRef<'_>, glyphs: u16) -> Result<(), FontPreflightError> {
    use FontPreflightError::{MissingTable, TableData};

    let cff = Tag::new(b"CFF ");
    let cff2 = Tag::new(b"CFF2");
    let (tag, data, version) = if let Some(data) = font.table_data(cff2) {
        (cff2, data, 2)
    } else {
        let data = font.table_data(cff).ok_or(MissingTable(cff))?;
        if !font.cff().is_ok_and(|table| table.names().count() == 1 && table.top_dicts().count() == 1) {
            return Err(TableData(cff));
        }
        (cff, data, 1)
    };
    let outlines = CffFontRef::new(data.as_bytes(), 0, None).map_err(|_| TableData(tag))?;
    if outlines.version() != version || outlines.num_glyphs() != u32::from(glyphs) {
        return Err(TableData(tag));
    }
    let strings = outlines.charstrings();
    // Index offsets are exposed zero-based. Reading every entry checks both of its endpoints.
    if strings.get_offset(0) != Some(0) || (0..usize::from(glyphs)).any(|index| strings.get(index).is_none()) {
        return Err(TableData(tag));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use write_fonts::FontBuilder;
    use write_fonts::tables::cmap::{Cmap, Cmap14, DefaultUvs, NonDefaultUvs, UnicodeRange, UvsMapping, VariationSelector};
    use write_fonts::tables::glyf::{Anchor, Bbox, Component, ComponentFlags, CompositeGlyph, GlyfLocaBuilder, Transform};
    use write_fonts::tables::head::Head;
    use write_fonts::tables::hhea::Hhea;
    use write_fonts::tables::hmtx::{Hmtx, LongMetric};
    use write_fonts::tables::maxp::Maxp;
    use write_fonts::tables::name::{Name, NameRecord};
    use write_fonts::tables::os2::Os2;
    use write_fonts::tables::post::Post;
    use write_fonts::types::{GlyphId, GlyphId16, NameId, Uint24};

    const LOCATIONS: &[u8] = &[0; 8];

    fn standalone(locations: Option<&[u8]>) -> Result<Vec<u8>, String> {
        let mut builder = FontBuilder::new();
        let cmap = Cmap::from_mappings([('A', GlyphId::new(1))]).map_err(|error| error.to_string())?;
        builder.add_table(&cmap).map_err(|error| error.to_string())?;
        builder.add_table(&Head { units_per_em: 1000, ..Head::default() }).map_err(|error| error.to_string())?;
        builder.add_table(&Hhea { number_of_h_metrics: 3, ..Hhea::default() }).map_err(|error| error.to_string())?;
        builder.add_table(&Hmtx::new(vec![LongMetric::new(600, 0); 3], Vec::new())).map_err(|error| error.to_string())?;
        let maxp = Maxp {
            num_glyphs: 3,
            max_points: Some(0),
            max_contours: Some(0),
            max_composite_points: Some(0),
            max_composite_contours: Some(0),
            max_zones: Some(1),
            max_twilight_points: Some(0),
            max_storage: Some(0),
            max_function_defs: Some(0),
            max_instruction_defs: Some(0),
            max_stack_elements: Some(0),
            max_size_of_instructions: Some(0),
            max_component_elements: Some(0),
            max_component_depth: Some(0),
        };
        builder.add_table(&maxp).map_err(|error| error.to_string())?;
        let name = Name::new(vec![NameRecord::new(3, 1, 0x409, NameId::new(1), "Preflight Example".to_owned().into())]);
        builder.add_table(&name).map_err(|error| error.to_string())?;
        let metrics = Os2 { ul_code_page_range_1: Some(1), ul_code_page_range_2: Some(0), ..Os2::default() };
        builder.add_table(&metrics).map_err(|error| error.to_string())?;
        builder.add_table(&Post::default()).map_err(|error| error.to_string())?;
        builder.add_raw(GLYF, Vec::new());
        if let Some(locations) = locations {
            builder.add_raw(LOCA, locations.to_vec());
        }
        Ok(builder.build())
    }

    fn with_table(bytes: &[u8], tag: Tag, replacement: &[u8]) -> Result<Vec<u8>, String> {
        let font = FontRef::new(bytes).map_err(|error| error.to_string())?;
        let mut builder = FontBuilder::new();
        for record in font.table_directory().table_records() {
            let table = record.tag();
            if table != tag {
                builder.add_raw(table, font.table_data(table).ok_or("missing table data")?.as_bytes().to_vec());
            }
        }
        builder.add_raw(tag, replacement.to_vec());
        Ok(builder.build())
    }

    fn cmap_with_subtable(subtable: &[u8], offset: u32) -> Vec<u8> {
        let mut cmap = vec![0, 0, 0, 1, 0, 3, 0, 1];
        cmap.extend_from_slice(&offset.to_be_bytes());
        cmap.resize(offset as usize, 0);
        cmap.extend_from_slice(subtable);
        cmap
    }

    #[test]
    fn reports_format_and_glyph_count_but_detects_missing_tables() -> Result<(), String> {
        let checked = preflight_font(&standalone(Some(LOCATIONS))?).map_err(|error| error.to_string())?;
        assert_eq!(checked, FontPreflight { format: FontBinaryFormat::TrueType, tables: 10, glyphs: 3 });
        assert_eq!(preflight_font(&standalone(None)?), Err(FontPreflightError::MissingTable(LOCA)));
        for locations in [&[][..], &[0, 0, 0, 1, 0, 0, 0, 0], &[0, 0, 0, 0, 0, 0, 0, 1]] {
            assert_eq!(preflight_font(&standalone(Some(locations))?), Err(FontPreflightError::TableData(LOCA)));
        }
        Ok(())
    }

    #[test]
    fn inspection_reports_names_unicode_mapping_and_advances() -> Result<(), String> {
        let bytes = standalone(Some(LOCATIONS))?;
        let report = inspect_font(&bytes).map_err(|error| error.to_string())?;
        assert_eq!(report.preflight, preflight_font(&bytes).map_err(|error| error.to_string())?);
        assert_eq!(report.sfnt_format, FontBinaryFormat::TrueType);
        assert_eq!(report.family.as_deref(), Some("Preflight Example"));
        assert_eq!(report.style, None);
        assert_eq!(report.postscript_name, None);
        assert!(!report.names_partial);
        assert_eq!(report.units_per_em, 1000);
        assert_eq!(report.mappings, vec![FontMapping { character: 'A', glyph: 1, advance: 600 }]);
        assert!(!report.coverage_partial);
        assert!(report.layout_features.is_empty());
        assert!(!report.layout_features_partial);
        assert_eq!(inspect_font(&standalone(None)?), Err(FontPreflightError::MissingTable(LOCA)));
        Ok(())
    }

    #[test]
    fn character_coverage_agrees_with_inspection_and_can_browse_before_outline_import() -> Result<(), String> {
        use crate::{FontCoverageError, font_character_coverage};

        let bytes = standalone(Some(LOCATIONS))?;
        let report = inspect_font(&bytes).map_err(|error| error.to_string())?;
        let coverage = font_character_coverage(&bytes, 0, bytes.len()).map_err(|error| error.to_string())?;
        assert_eq!(coverage.mappings, report.mappings);
        assert_eq!(coverage.coverage_partial, report.coverage_partial);
        assert_eq!(coverage.units_per_em, report.units_per_em);
        let without_outlines = standalone(None)?;
        assert!(inspect_font(&without_outlines).is_err());
        let browse = font_character_coverage(&without_outlines, 0, without_outlines.len()).map_err(|error| error.to_string())?;
        assert_eq!(browse, coverage);
        assert!(matches!(font_character_coverage(&bytes, 1, bytes.len()), Err(FontCoverageError::FaceIndex)));
        assert!(matches!(font_character_coverage(&bytes, 0, bytes.len() - 1), Err(FontCoverageError::TooLarge)));
        Ok(())
    }

    #[test]
    fn character_coverage_uses_the_selected_physical_collection_face() -> Result<(), String> {
        use crate::{FontCoverageError, encode_font_collection, font_character_coverage};

        let first = standalone(Some(LOCATIONS))?;
        let map = cmap_with_encodings(&[([3, 10], &grouped_map(12, &[[0x4e00, 0x4e00, 2]]))]);
        let second = with_table(&first, CMAP, &map)?;
        let collection = encode_font_collection(&[&first, &second], 32 * 1024).map_err(|error| error.to_string())?;
        let face_a = font_character_coverage(&collection, 0, collection.len()).map_err(|error| error.to_string())?;
        let face_b = font_character_coverage(&collection, 1, collection.len()).map_err(|error| error.to_string())?;
        assert_eq!(face_a.face_index, 0);
        assert_eq!(face_b.face_index, 1);
        assert_eq!(face_a.mappings, [FontMapping { character: 'A', glyph: 1, advance: 600 }]);
        assert_eq!(face_b.mappings, [FontMapping { character: '\u{4e00}', glyph: 2, advance: 600 }]);
        assert!(matches!(font_character_coverage(&collection, 2, collection.len()), Err(FontCoverageError::FaceIndex)));
        Ok(())
    }

    #[test]
    fn character_coverage_rejects_broken_maps_and_marks_bounded_results_partial() -> Result<(), String> {
        use crate::{FontCoverageError, font_character_coverage};

        let font = standalone(Some(LOCATIONS))?;
        let damaged = cmap_with_encodings(&[([3, 10], &grouped_map(12, &[[0x41, 0x41, 3]]))]);
        let bytes = with_table(&font, CMAP, &damaged)?;
        assert!(
            matches!(font_character_coverage(&bytes, 0, bytes.len()), Err(FontCoverageError::Font(FontPreflightError::TableData(tag))) if tag == CMAP)
        );

        // One compact format 13 group aliases more Unicode scalars than the browser's mapping budget.
        let compact = cmap_with_encodings(&[([3, 10], &grouped_map(13, &[[0x10000, 0x10000 + MAX_INSPECTION_MAPPINGS as u32, 1]]))]);
        let bytes = with_table(&font, CMAP, &compact)?;
        let coverage = font_character_coverage(&bytes, 0, bytes.len()).map_err(|error| error.to_string())?;
        assert_eq!(coverage.mappings.len(), MAX_INSPECTION_MAPPINGS);
        assert_eq!(coverage.mappings.first().map(|mapping| mapping.character), Some('\u{10000}'));
        assert!(coverage.coverage_partial);
        Ok(())
    }

    #[test]
    fn character_coverage_rejects_ambiguous_standalone_directory() -> Result<(), String> {
        use crate::{FontCoverageError, font_character_coverage};

        let font = standalone(Some(LOCATIONS))?;
        let extra_tag = Tag::new(b"cmbp");
        let extra_map = cmap_with_encodings(&[([3, 10], &grouped_map(12, &[[0x42, 0x42, 2]]))]);
        let mut bytes = with_table(&font, extra_tag, &extra_map)?;
        let font = FontRef::new(&bytes).map_err(|error| error.to_string())?;
        let directory = font.table_directory();
        let index = directory.table_records().iter().position(|record| record.tag() == extra_tag).ok_or("Missing fixture table")?;
        let tag_start = directory.table_records_byte_range().start + index * 16;
        bytes[tag_start..tag_start + 4].copy_from_slice(b"cmap");
        assert!(matches!(font_character_coverage(&bytes, 0, bytes.len()), Err(FontCoverageError::Font(FontPreflightError::Directory))));
        Ok(())
    }

    #[test]
    fn inspection_uses_typographic_names_and_inherited_advances() -> Result<(), String> {
        let mut bytes = standalone(Some(LOCATIONS))?;
        let names = Name::new(vec![
            NameRecord::new(3, 1, 0x409, NameId::new(1), "Legacy Family".to_owned().into()),
            NameRecord::new(3, 1, 0x409, NameId::new(2), "Regular".to_owned().into()),
            NameRecord::new(3, 1, 0x409, NameId::new(6), "X".repeat(MAX_INSPECTION_NAME + 1).into()),
            NameRecord::new(3, 1, 0x409, NameId::new(16), "Design Family".to_owned().into()),
            NameRecord::new(3, 1, 0x409, NameId::new(17), "Semibold".to_owned().into()),
        ]);
        let name = write_fonts::dump_table(&names).map_err(|error| error.to_string())?;
        bytes = with_table(&bytes, NAME, &name)?;
        let hhea = write_fonts::dump_table(&Hhea { number_of_h_metrics: 1, ..Hhea::default() }).map_err(|error| error.to_string())?;
        bytes = with_table(&bytes, HHEA, &hhea)?;
        let hmtx = write_fonts::dump_table(&Hmtx::new(vec![LongMetric::new(725, 0)], vec![0, 0])).map_err(|error| error.to_string())?;
        bytes = with_table(&bytes, HMTX, &hmtx)?;
        let report = inspect_font(&bytes).map_err(|error| error.to_string())?;
        assert_eq!(report.family.as_deref(), Some("Design Family"));
        assert_eq!(report.style.as_deref(), Some("Semibold"));
        assert_eq!(report.postscript_name, None);
        assert!(report.names_partial, "the long name must not be truncated and compared as if complete");
        assert_eq!(report.mappings, vec![FontMapping { character: 'A', glyph: 1, advance: 725 }]);
        Ok(())
    }

    #[test]
    fn inspection_reports_layout_tags_and_unreadable_layout() -> Result<(), String> {
        let bytes = standalone(Some(LOCATIONS))?;
        let gpos = Tag::new(b"GPOS");
        // Version 1.0, empty script and lookup lists, and one feature record for kern.
        let mut layout = vec![0, 1, 0, 0, 0, 10, 0, 12, 0, 24, 0, 0, 0, 1];
        layout.extend_from_slice(b"kern");
        layout.extend_from_slice(&[0, 8, 0, 0, 0, 0, 0, 0]);
        let good = inspect_font(&with_table(&bytes, gpos, &layout)?).map_err(|error| error.to_string())?;
        assert_eq!(good.layout_features, vec![*b"kern"]);
        assert!(!good.layout_features_partial);
        let both = with_table(&bytes, gpos, &layout)?;
        layout[14..18].copy_from_slice(b"liga");
        let both = inspect_font(&with_table(&both, Tag::new(b"GSUB"), &layout)?).map_err(|error| error.to_string())?;
        assert_eq!(both.layout_features, vec![*b"kern", *b"liga"]);
        assert!(!both.layout_features_partial);
        let damaged = inspect_font(&with_table(&bytes, gpos, &[0])?).map_err(|error| error.to_string())?;
        assert!(damaged.layout_features.is_empty());
        assert!(damaged.layout_features_partial, "unreadable layout cannot claim complete feature coverage");
        Ok(())
    }

    #[test]
    fn inspection_marks_an_unsupported_nominal_map_as_partial() -> Result<(), String> {
        let bytes = standalone(Some(LOCATIONS))?;
        let mut format0 = vec![0; 262];
        format0[2..4].copy_from_slice(&262_u16.to_be_bytes());
        format0[6 + usize::from(b'A')] = 1;
        let bytes = with_table(&bytes, CMAP, &cmap_with_subtable(&format0, 12))?;
        let report = inspect_font(&bytes).map_err(|error| error.to_string())?;
        assert!(report.mappings.is_empty());
        assert!(report.coverage_partial, "the text reader only supplies nominal format 4 and 12 maps");
        Ok(())
    }

    /// Mac code 0x8E is `é`. Code 0xE7 is `Á`, which comes before `é` in code point order.
    #[test]
    fn inspection_lists_the_characters_of_a_mac_roman_only_font() -> Result<(), String> {
        let font = standalone(Some(LOCATIONS))?;
        let mut roman = vec![0; 262];
        roman[2..4].copy_from_slice(&262_u16.to_be_bytes());
        for (code, glyph) in [(b'A', 1), (0x8E, 1), (0xE7, 2)] {
            roman[6 + usize::from(code)] = glyph;
        }
        let bytes = with_table(&font, CMAP, &cmap_with_encodings(&[([1, 0], &roman)]))?;
        let report = inspect_font(&bytes).map_err(|error| error.to_string())?;
        assert_eq!(report.mappings.iter().map(|m| (m.character, m.glyph)).collect::<Vec<_>>(), [('A', 1), ('Á', 2), ('é', 1)]);
        assert!(!report.coverage_partial);
        let coverage = crate::font_character_coverage(&bytes, 0, bytes.len()).map_err(|error| error.to_string())?;
        assert_eq!((coverage.mappings, coverage.coverage_partial), (report.mappings, false));
        let japanese = with_table(&font, CMAP, &cmap_with_encodings(&[([1, 1], &roman)]))?;
        let report = inspect_font(&japanese).map_err(|error| error.to_string())?;
        assert!(report.mappings.is_empty() && report.coverage_partial, "Mac Japanese codes are not read");
        Ok(())
    }

    #[test]
    fn inspection_marks_a_mapping_list_beyond_its_budget_as_partial() -> Result<(), String> {
        let bytes = standalone(Some(LOCATIONS))?;
        let count = MAX_INSPECTION_MAPPINGS as u32 + 1;
        let mut format12 = vec![0, 12, 0, 0];
        format12.extend_from_slice(&(16 + count * 12).to_be_bytes());
        format12.extend_from_slice(&0_u32.to_be_bytes());
        format12.extend_from_slice(&count.to_be_bytes());
        for code in 0x10000..0x10000 + count {
            format12.extend([code, code, 1].into_iter().flat_map(u32::to_be_bytes));
        }
        let mut cmap = cmap_with_subtable(&format12, 12);
        cmap[6..8].copy_from_slice(&10_u16.to_be_bytes());
        let bytes = with_table(&bytes, CMAP, &cmap)?;
        let report = inspect_font(&bytes).map_err(|error| error.to_string())?;
        assert_eq!(report.mappings.len(), MAX_INSPECTION_MAPPINGS);
        assert_eq!(report.mappings[0], FontMapping { character: '\u{10000}', glyph: 1, advance: 600 });
        assert!(report.coverage_partial);
        Ok(())
    }

    /// A format 12 or 13 subtable, which have the same layout.
    fn grouped_map(format: u16, groups: &[[u32; 3]]) -> Vec<u8> {
        let count = groups.len() as u32;
        let mut table = [format, 0].into_iter().flat_map(u16::to_be_bytes).collect::<Vec<_>>();
        table.extend([16 + count * 12, 0, count].into_iter().chain(groups.iter().flatten().copied()).flat_map(u32::to_be_bytes));
        table
    }

    /// A cmap table with one subtable for each platform and encoding.
    fn cmap_with_encodings(subtables: &[([u16; 2], &[u8])]) -> Vec<u8> {
        let mut cmap = [0, subtables.len() as u16].into_iter().flat_map(u16::to_be_bytes).collect::<Vec<_>>();
        let mut offset = 4 + subtables.len() * 8;
        for (encoding, subtable) in subtables {
            cmap.extend(encoding.iter().flat_map(|value| value.to_be_bytes()));
            cmap.extend((offset as u32).to_be_bytes());
            offset += subtable.len();
        }
        cmap.extend(subtables.iter().flat_map(|(_, subtable)| subtable.iter().copied()));
        cmap
    }

    #[test]
    fn inspection_covers_the_last_scalar_and_reports_codes_past_it() -> Result<(), String> {
        let font = standalone(Some(LOCATIONS))?;
        let last = FontMapping { character: char::MAX, glyph: 1, advance: 600 };
        for format in [12, 13] {
            for (case, groups, mappings, partial) in [
                ("last scalar", &[[0x10_ffff, 0x10_ffff, 1]][..], vec![last], false),
                ("last scalar and an invalid code", &[[0x10_ffff, 0x11_0000, 1]], vec![last], true),
                ("only invalid codes", &[[0x11_0000, 0x11_0000, 1]], vec![], true),
                ("invalid code before an unmapped one", &[[0x11_0000, 0x11_0000, 1], [u32::MAX, u32::MAX, 0]], vec![], true),
                ("unmapped invalid code", &[[0x10_ffff, 0x10_ffff, 1], [0x11_0000, 0x11_0000, 0]], vec![last], false),
            ] {
                let cmap = cmap_with_encodings(&[([3, 10], &grouped_map(format, groups))]);
                let report = inspect_font(&with_table(&font, CMAP, &cmap)?).map_err(|error| error.to_string())?;
                assert_eq!((report.mappings, report.coverage_partial), (mappings, partial), "format {format}, {case}");
            }
        }
        Ok(())
    }

    #[test]
    fn inspection_reports_a_unicode_map_the_reader_passes_over() -> Result<(), String> {
        let font = standalone(Some(LOCATIONS))?;
        let basic: Vec<u8> = [4u16, 32, 0, 4, 4, 1, 0, 65, 0xffff, 0, 65, 0xffff, 0xffc0, 1, 0, 0].into_iter().flat_map(u16::to_be_bytes).collect();
        // Format 10 maps U+1F600 to glyph 2. The reader uses the format 4 map instead.
        let full = [0, 10, 0, 0, 0, 0, 0, 22, 0, 0, 0, 0, 0, 1, 0xf6, 0, 0, 0, 0, 1, 0, 2];
        let mut roman = vec![0; 262];
        roman[2..4].copy_from_slice(&262_u16.to_be_bytes());
        for (case, subtables, partial) in [
            ("unsupported Unicode map", [([3, 1], &basic[..]), ([3, 10], &full[..])], true),
            ("map in another character set", [([1, 0], &roman[..]), ([3, 1], &basic[..])], false),
            ("ASCII map", [([2, 0], &roman[..]), ([3, 1], &basic[..])], false),
            ("ISO 10646 map", [([2, 1], &roman[..]), ([3, 1], &basic[..])], true),
            ("ISO 8859-1 map", [([2, 2], &roman[..]), ([3, 1], &basic[..])], false),
        ] {
            let report = inspect_font(&with_table(&font, CMAP, &cmap_with_encodings(&subtables))?).map_err(|error| error.to_string())?;
            assert_eq!(report.mappings, vec![FontMapping { character: 'A', glyph: 1, advance: 600 }], "{case}");
            assert_eq!(report.coverage_partial, partial, "{case}");
        }
        // The ASCII record comes first and points at the subtable of the unsupported Unicode record.
        let mut shared = cmap_with_encodings(&[([2, 0], &[]), ([3, 1], &roman), ([3, 10], &basic)]);
        shared.copy_within(16..20, 8);
        let report = inspect_font(&with_table(&font, CMAP, &shared)?).map_err(|error| error.to_string())?;
        assert!(report.coverage_partial, "subtable shared by an ASCII and a Unicode record");
        Ok(())
    }

    /// A name table from platform, encoding, language and name IDs with their stored strings.
    fn name_table(records: &[([u16; 4], &[u8])]) -> Vec<u8> {
        let count = records.len() as u16;
        let mut table = [0, count, 6 + count * 12].into_iter().flat_map(u16::to_be_bytes).collect::<Vec<_>>();
        let mut offset = 0;
        for (ids, string) in records {
            let length = string.len() as u16;
            table.extend(ids.iter().copied().chain([length, offset]).flat_map(u16::to_be_bytes));
            offset += length;
        }
        table.extend(records.iter().flat_map(|(_, string)| string.iter().copied()));
        table
    }

    #[test]
    fn inspection_reports_names_it_cannot_decode() -> Result<(), String> {
        let font = standalone(Some(LOCATIONS))?;
        const JAPANESE: u16 = 0x411;
        const ENGLISH: u16 = 0x409;
        let legacy: ([u16; 4], &[u8]) = ([1, 0, 0, 1], b"Legacy");
        for (case, typographic, family, partial) in [
            ("no typographic name", vec![], "Legacy", false),
            ("blank name", vec![([3, 1, ENGLISH, 16], &b"\0 "[..])], "Legacy", false),
            ("empty name in an unsupported encoding", vec![([3, 2, ENGLISH, 16], b"")], "Legacy", false),
            ("only an unsupported encoding", vec![([3, 2, JAPANESE, 16], b"\x83\x65")], "Legacy", true),
            ("blank name beside an unsupported one", vec![([3, 1, ENGLISH, 16], b"\0 "), ([3, 2, ENGLISH, 16], b"Te")], "Legacy", true),
            ("UTF-16 cut within a code unit", vec![([3, 1, ENGLISH, 16], b"\0A\0")], "Legacy", true),
            ("damaged name before a readable one", vec![([0, 3, 0, 16], b"\0A\0"), ([0, 4, 0, 16], b"\0B")], "B", false),
            ("damaged name after a readable one", vec![([0, 3, 0, 16], b"\0B"), ([0, 4, 0, 16], b"\0A\0")], "B", false),
            ("damaged name beside a blank one", vec![([0, 3, 0, 16], b"\0A\0"), ([0, 4, 0, 16], b"\0 ")], "Legacy", true),
            ("damaged English name", vec![([3, 1, JAPANESE, 16], b"\x30\xc6"), ([3, 10, ENGLISH, 16], b"\0T\0")], "\u{30c6}", true),
            ("unpaired surrogate", vec![([3, 1, ENGLISH, 16], b"\0A\xd8\0")], "Legacy", true),
            ("stored replacement character", vec![([3, 1, ENGLISH, 16], b"\0A\xff\xfd")], "A\u{fffd}", false),
            ("readable name in another language", vec![([1, 1, 11, 16], b"\x83\x65"), ([3, 1, 0x40c, 16], b"\0F")], "F", true),
            ("same language in both encodings", vec![([1, 1, 11, 16], b"\x83\x65"), ([3, 1, JAPANESE, 16], b"\x30\xc6")], "\u{30c6}", false),
            ("unsupported English name", vec![([3, 1, JAPANESE, 16], b"\x30\xc6"), ([3, 2, ENGLISH, 16], b"Te")], "\u{30c6}", true),
            ("later English name", vec![([3, 1, JAPANESE, 16], b"\x30\xc6"), ([3, 10, ENGLISH, 16], b"\0T")], "T", false),
        ] {
            let records: Vec<_> = std::iter::once(legacy).chain(typographic).collect();
            let report = inspect_font(&with_table(&font, NAME, &name_table(&records))?).map_err(|error| error.to_string())?;
            assert_eq!((report.family.as_deref(), report.names_partial), (Some(family), partial), "{case}");
        }
        Ok(())
    }

    #[test]
    fn distinguishes_table_damage_from_a_stale_font_checksum() -> Result<(), String> {
        let good = standalone(Some(LOCATIONS))?;
        let font = FontRef::new(&good).map_err(|error| error.to_string())?;
        let records = font.table_directory().table_records();
        let tag = Tag::new(b"name");
        let name = records.iter().find(|record| record.tag() == tag).ok_or("no name record")?;
        let head = records.iter().find(|record| record.tag() == HEAD).ok_or("no head record")?;
        let mut table_damage = good.clone();
        table_damage[name.offset() as usize] ^= 1;
        assert_eq!(preflight_font(&table_damage), Err(FontPreflightError::TableChecksum(tag)));
        let mut stale_adjustment = good.clone();
        stale_adjustment[head.offset() as usize + 8] ^= 1;
        assert_eq!(preflight_font(&stale_adjustment), Err(FontPreflightError::FontChecksum));
        Ok(())
    }

    #[test]
    fn rejects_truncated_tables_and_distinguishes_unsupported_containers() -> Result<(), String> {
        let mut bytes = standalone(Some(LOCATIONS))?;
        bytes[20..24].copy_from_slice(&u32::MAX.to_be_bytes());
        assert!(matches!(preflight_font(&bytes), Err(FontPreflightError::TableRange(_))));
        assert_eq!(preflight_font(b"ttcf"), Err(FontPreflightError::Collection));
        assert_eq!(preflight_font(b"<svg"), Err(FontPreflightError::UnsupportedFormat));
        Ok(())
    }

    #[test]
    fn rejects_checksum_valid_but_incomplete_character_maps_and_metrics() -> Result<(), String> {
        let good = standalone(Some(LOCATIONS))?;
        for (tag, damaged) in [(CMAP, &[0, 0, 0, 1][..]), (HMTX, &[][..])] {
            assert_eq!(preflight_font(&with_table(&good, tag, damaged)?), Err(FontPreflightError::TableData(tag)));
        }
        Ok(())
    }

    #[test]
    fn bounds_format_four_segments_by_the_declared_subtable_length() -> Result<(), String> {
        let good = standalone(Some(LOCATIONS))?;
        let words: [u16; 16] = [4, 32, 0, 4, 4, 1, 0, 65, 0xffff, 0, 65, 0xffff, 0xffc0, 1, 0, 0];
        let subtable: Vec<u8> = words.into_iter().flat_map(u16::to_be_bytes).collect();
        for offset in [12, 20] {
            assert!(preflight_font(&with_table(&good, CMAP, &cmap_with_subtable(&subtable, offset))?).is_ok());
        }
        // Retain the common full-repertoire format as well as the BMP format.
        let mut full_repertoire = vec![0, 12, 0, 0];
        for value in [28u32, 0, 1, 0x10000, 0x10000, 1] {
            full_repertoire.extend_from_slice(&value.to_be_bytes());
        }
        let mut full_cmap = cmap_with_subtable(&full_repertoire, 12);
        full_cmap[7] = 10;
        assert!(preflight_font(&with_table(&good, CMAP, &full_cmap)?).is_ok());
        for length in [0u16, 16, 18, 22, 26, 30, 31, 34] {
            let mut damaged = subtable.clone();
            damaged[2..4].copy_from_slice(&length.to_be_bytes());
            assert_eq!(preflight_font(&with_table(&good, CMAP, &cmap_with_subtable(&damaged, 12))?), Err(FontPreflightError::TableData(CMAP)));
        }
        for length in [16usize, 18, 22, 26, 30] {
            let mut damaged = subtable[..length].to_vec();
            damaged[2..4].copy_from_slice(&(length as u16).to_be_bytes());
            assert_eq!(preflight_font(&with_table(&good, CMAP, &cmap_with_subtable(&damaged, 12))?), Err(FontPreflightError::TableData(CMAP)));
        }
        for count in [0u16, 3, 6] {
            let mut damaged = subtable.clone();
            damaged[6..8].copy_from_slice(&count.to_be_bytes());
            assert_eq!(preflight_font(&with_table(&good, CMAP, &cmap_with_subtable(&damaged, 12))?), Err(FontPreflightError::TableData(CMAP)));
        }
        Ok(())
    }

    #[test]
    fn rejects_missing_format_twelve_groups_with_rebuilt_checksums() -> Result<(), String> {
        let good = standalone(Some(LOCATIONS))?;
        let mut subtable = vec![0, 12, 0, 0];
        for value in [28u32, 0, 1, 0x10000, 0x10000, 1] {
            subtable.extend_from_slice(&value.to_be_bytes());
        }
        // A complete header is insufficient: every declared group must fit the declared length,
        // even if bytes beyond that length could otherwise supply the missing group.
        for (available, length, groups) in [(16usize, 16u32, 1u32), (28, 16, 1), (27, 28, 1), (28, 28, 2), (28, 28, u32::MAX)] {
            let mut damaged = subtable[..available].to_vec();
            damaged[4..8].copy_from_slice(&length.to_be_bytes());
            damaged[12..16].copy_from_slice(&groups.to_be_bytes());
            assert_eq!(preflight_font(&with_table(&good, CMAP, &cmap_with_subtable(&damaged, 12))?), Err(FontPreflightError::TableData(CMAP)));
        }
        // Different encodings can share the same full-repertoire subtable.
        let mut shared = vec![0, 0, 0, 2, 0, 0, 0, 4, 0, 0, 0, 20, 0, 3, 0, 10, 0, 0, 0, 20];
        shared.extend_from_slice(&subtable);
        assert!(preflight_font(&with_table(&good, CMAP, &shared)?).is_ok());
        Ok(())
    }

    #[test]
    fn character_maps_cannot_refer_to_a_glyph_past_the_font() -> Result<(), String> {
        let good = standalone(Some(LOCATIONS))?;
        let check = |subtable: &[u8]| with_table(&good, CMAP, &cmap_with_subtable(subtable, 12)).map(|font| preflight_font(&font));
        let direct = |delta: i16| {
            [4, 32, 0, 4, 4, 1, 0, 65, 0xffff, 0, 65, 0xffff, delta as u16, 1, 0, 0].into_iter().flat_map(u16::to_be_bytes).collect::<Vec<_>>()
        };
        let indirect = |delta: u16, glyph: u16| {
            [4, 34, 0, 4, 4, 1, 0, 65, 0xffff, 0, 65, 0xffff, delta, 1, 4, 0, glyph].into_iter().flat_map(u16::to_be_bytes).collect::<Vec<_>>()
        };
        let grouped = |first_glyph: u32| {
            let mut table = vec![0, 12, 0, 0];
            table.extend([28, 0, 1, 0x10000, 0x10001, first_glyph].into_iter().flat_map(u32::to_be_bytes));
            table
        };
        for subtable in [direct(-64), direct(-63), indirect(1, 1), indirect(3, 0), grouped(1)] {
            assert_eq!(check(&subtable)?.map(|font| font.glyphs), Ok(3));
        }
        for (kind, subtable) in [("direct delta", direct(-62)), ("array delta", indirect(2, 1)), ("sequential group", grouped(2))] {
            assert_eq!(check(&subtable)?, Err(FontPreflightError::TableData(CMAP)), "{kind}");
        }
        Ok(())
    }

    #[test]
    fn format_four_requires_ordered_segments() -> Result<(), String> {
        let good = standalone(Some(LOCATIONS))?;
        let check = |first, second| {
            let words: [u16; 20] = [4, 40, 0, 6, 4, 1, 2, first, second, 0xffff, 0, first, second, 0xffff, 0xffc0, 0xffc0, 1, 0, 0, 0];
            let subtable: Vec<u8> = words.into_iter().flat_map(u16::to_be_bytes).collect();
            with_table(&good, CMAP, &cmap_with_subtable(&subtable, 12)).map(|font| preflight_font(&font))
        };
        assert_eq!(check(65, 66)?.map(|font| font.glyphs), Ok(3));
        assert_eq!(check(66, 65)?, Err(FontPreflightError::TableData(CMAP)));
        Ok(())
    }

    #[test]
    fn grouped_character_maps_require_ordered_disjoint_ranges() -> Result<(), String> {
        let font = standalone(Some(LOCATIONS))?;
        for format in [8u16, 12, 13] {
            let check = |groups: [(u32, u32, u32); 2]| {
                let header_size = if format == 8 { 8208 } else { 16 };
                let mut subtable = vec![0; header_size];
                subtable[..2].copy_from_slice(&format.to_be_bytes());
                subtable[4..8].copy_from_slice(&((header_size + 24) as u32).to_be_bytes());
                subtable[header_size - 4..].copy_from_slice(&2u32.to_be_bytes());
                for (start, end, glyph) in groups {
                    subtable.extend([start, end, glyph].into_iter().flat_map(u32::to_be_bytes));
                }
                with_table(&font, CMAP, &cmap_with_subtable(&subtable, 12)).map(|font| preflight_font(&font))
            };
            assert_eq!(check([(65, 65, 1), (66, 66, 2)])?.map(|font| font.glyphs), Ok(3));
            assert_eq!(check([(66, 66, 2), (65, 65, 1)])?, Err(FontPreflightError::TableData(CMAP)));
            assert_eq!(check([(65, 66, 1), (66, 66, 2)])?, Err(FontPreflightError::TableData(CMAP)));
        }
        Ok(())
    }

    #[test]
    fn accepts_ordered_default_ranges_and_explicit_variation_glyphs() -> Result<(), String> {
        let ranges = DefaultUvs::new(2, vec![UnicodeRange::new(Uint24::new(0x41), 1), UnicodeRange::new(Uint24::new(0x44), 0)]);
        let mappings = NonDefaultUvs::new(2, vec![UvsMapping::new(Uint24::new(0x43), 1), UvsMapping::new(Uint24::new(0x45), 2)]);
        let selectors =
            vec![VariationSelector::new(Uint24::new(0xfe00), Some(ranges), Some(mappings)), VariationSelector::new(Uint24::new(0xfe01), None, None)];
        let table = write_fonts::dump_table(&Cmap14::new(selectors)).map_err(|error| error.to_string())?;
        let font = with_table(&standalone(Some(LOCATIONS))?, CMAP, &cmap_with_subtable(&table, 12))?;
        assert!(preflight_font(&font).is_ok());
        Ok(())
    }

    #[test]
    fn accepts_a_composite_with_translated_components() -> Result<(), String> {
        let bounds = Bbox::default();
        let component = |x| Component::new(GlyphId16::new(2), Anchor::Offset { x, y: 0 }, Transform::default(), ComponentFlags::default());
        let mut composite = CompositeGlyph::new(component(0), bounds);
        composite.add_component(component(60), bounds);
        composite.set_instructions(&[0x22]); // CLEAR, which leaves the glyph outline as drawn.
        let mut outlines = GlyfLocaBuilder::new();
        outlines.add_glyph(&write_fonts::tables::glyf::Glyph::Empty).map_err(|error| error.to_string())?;
        outlines.add_glyph(&composite).map_err(|error| error.to_string())?;
        outlines.add_glyph(&write_fonts::tables::glyf::Glyph::Empty).map_err(|error| error.to_string())?;
        let (glyf, loca, _) = outlines.build();
        let mut glyf = write_fonts::dump_table(&glyf).map_err(|error| error.to_string())?;
        let loca = write_fonts::dump_table(&loca).map_err(|error| error.to_string())?;
        let template = standalone(Some(&loca))?;
        let font = with_table(&template, GLYF, &glyf)?;
        assert!(preflight_font(&font).is_ok());

        // Move the composite instruction flag from the last component to the first.
        // Both offsets fit in byte arguments, so each component occupies six bytes.
        let first_flags = 10;
        let last_flags = first_flags + 6;
        let instructions_bit = (CompositeGlyphFlags::WE_HAVE_INSTRUCTIONS.bits() >> 8) as u8;
        assert_ne!(glyf[last_flags] & instructions_bit, 0);
        glyf[first_flags] |= instructions_bit;
        glyf[last_flags] &= !instructions_bit;
        assert!(preflight_font(&with_table(&template, GLYF, &glyf)?).is_ok());
        Ok(())
    }

    fn compact_font(tag: Tag, outlines: &[u8]) -> Result<Vec<u8>, String> {
        let good = standalone(Some(LOCATIONS))?;
        let font = FontRef::new(&good).map_err(|error| error.to_string())?;
        let mut builder = FontBuilder::new();
        for record in font.table_directory().table_records() {
            let tag = record.tag();
            if ![GLYF, LOCA, MAXP].contains(&tag) {
                builder.add_raw(tag, font.table_data(tag).ok_or("missing table data")?.as_bytes().to_vec());
            }
        }
        builder.add_raw(MAXP, vec![0, 0, 0x50, 0, 0, 3]);
        builder.add_raw(tag, outlines.to_vec());
        Ok(builder.build())
    }

    #[test]
    fn compact_outlines_require_valid_charstring_ranges() -> Result<(), String> {
        let cff = [1, 0, 4, 4, 0, 1, 1, 1, 2, b'A', 0, 1, 1, 1, 3, 160, 17, 0, 0, 0, 0, 0, 3, 1];
        // CFF2 requires a Font DICT INDEX before the CharStrings being tested.
        let cff2 = [2, 0, 5, 0, 5, 163, 17, 153, 12, 36, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 4, 139, 153, 18, 0, 0, 0, 3, 1];
        for (tag, header) in [(Tag::new(b"CFF "), cff.as_slice()), (Tag::new(b"CFF2"), cff2.as_slice())] {
            let check = |offsets: [u8; 4]| {
                let mut outlines = header.to_vec();
                outlines.extend(offsets);
                outlines.extend([14, 14]);
                compact_font(tag, &outlines).map(|font| preflight_font(&font))
            };
            assert_eq!(check([1, 2, 3, 3])?.map(|font| font.glyphs), Ok(3), "equal offsets leave a valid empty record in {tag}");
            for offsets in [[1, 2, 1, 3], [1, 0, 2, 3], [2, 2, 3, 3], [1, 2, 3, 4]] {
                assert_eq!(check(offsets)?, Err(FontPreflightError::TableData(tag)), "{tag} offsets {offsets:?}");
            }
        }
        Ok(())
    }

    #[test]
    fn bounds_other_character_map_arrays_and_offset_targets() -> Result<(), String> {
        let good = standalone(Some(LOCATIONS))?;
        // Each array has its required payload, then loses its final byte while
        // the declared length is updated, so the bounded header alone still fits.
        for (format, length, count_field) in [(0u16, 262usize, None), (6, 12, Some(8)), (8, 8220, Some(8204)), (10, 22, Some(16)), (13, 28, Some(12))]
        {
            let mut subtable = vec![0; length];
            subtable[..2].copy_from_slice(&format.to_be_bytes());
            if let Some(field) = count_field {
                if format == 6 {
                    subtable[field..field + 2].copy_from_slice(&1u16.to_be_bytes());
                } else {
                    subtable[field..field + 4].copy_from_slice(&1u32.to_be_bytes());
                }
            }
            for truncated in [false, true] {
                if truncated {
                    subtable.pop();
                }
                let length = subtable.len();
                if format <= 6 {
                    subtable[2..4].copy_from_slice(&(length as u16).to_be_bytes());
                } else {
                    subtable[4..8].copy_from_slice(&(length as u32).to_be_bytes());
                }
                let result = preflight_font(&with_table(&good, CMAP, &cmap_with_subtable(&subtable, 12))?);
                if truncated {
                    assert_eq!(result, Err(FontPreflightError::TableData(CMAP)));
                } else {
                    assert!(result.is_ok());
                }
            }
        }

        let mut format_two = vec![0; 528];
        format_two[..4].copy_from_slice(&[0, 2, 2, 16]);
        format_two[520..522].copy_from_slice(&1u16.to_be_bytes());
        format_two[524..526].copy_from_slice(&2u16.to_be_bytes());
        format_two[518..520].copy_from_slice(&255u16.to_be_bytes());
        assert!(preflight_font(&with_table(&good, CMAP, &cmap_with_subtable(&format_two, 12))?).is_ok());
        let mut outside_byte = format_two.clone();
        outside_byte[518..520].copy_from_slice(&256u16.to_be_bytes());
        assert_eq!(preflight_font(&with_table(&good, CMAP, &cmap_with_subtable(&outside_byte, 12))?), Err(FontPreflightError::TableData(CMAP)));
        let words: [u16; 17] = [4, 34, 0, 4, 4, 1, 0, 65, 0xffff, 0, 65, 0xffff, 0, 1, 4, 0, 1];
        let format_four: Vec<u8> = words.into_iter().flat_map(u16::to_be_bytes).collect();
        for (valid, field) in [(&format_two, 524usize), (&format_four, 28)] {
            assert!(preflight_font(&with_table(&good, CMAP, &cmap_with_subtable(valid, 12))?).is_ok());
            for offset in [1u16, if field == 524 { 4 } else { 2 }, 6, u16::MAX] {
                let mut damaged = valid.clone();
                damaged[field..field + 2].copy_from_slice(&offset.to_be_bytes());
                assert_eq!(preflight_font(&with_table(&good, CMAP, &cmap_with_subtable(&damaged, 12))?), Err(FontPreflightError::TableData(CMAP)));
            }
        }

        let format_fourteen =
            vec![0, 14, 0, 0, 0, 38, 0, 0, 0, 1, 0x0e, 1, 0, 0, 0, 0, 21, 0, 0, 0, 29, 0, 0, 0, 1, 0, 0, 65, 0, 0, 0, 0, 1, 0, 0, 65, 0, 1];
        assert!(preflight_font(&with_table(&good, CMAP, &cmap_with_subtable(&format_fourteen, 12))?).is_ok());
        for (field, value) in [(6, 2u32), (13, 1), (13, 38), (17, 38), (21, 2), (29, 2)] {
            let mut damaged = format_fourteen.clone();
            damaged[field..field + 4].copy_from_slice(&value.to_be_bytes());
            assert_eq!(
                preflight_font(&with_table(&good, CMAP, &cmap_with_subtable(&damaged, 12))?),
                Err(FontPreflightError::TableData(CMAP)),
                "format 14, field {field}, value {value}"
            );
        }
        let mut shared_uvs = vec![0, 14, 0, 0, 0, 40, 0, 0, 0, 2];
        for selector in [0, 1] {
            shared_uvs.extend_from_slice(&[0x0e, 1, selector, 0, 0, 0, 32, 0, 0, 0, 0]);
        }
        shared_uvs.extend_from_slice(&[0, 0, 0, 1, 0, 0, 65, 0]);
        assert!(preflight_font(&with_table(&good, CMAP, &cmap_with_subtable(&shared_uvs, 12))?).is_ok());
        Ok(())
    }

    #[test]
    fn requires_maxp_version_and_payload_for_the_sfnt_outline_flavor() -> Result<(), String> {
        let good = standalone(Some(LOCATIONS))?;
        let font = FontRef::new(&good).map_err(|error| error.to_string())?;
        let maxp = font.table_data(MAXP).ok_or("missing maxp")?.as_bytes();
        for length in [0usize, 5, 6, 16, 31] {
            assert_eq!(preflight_font(&with_table(&good, MAXP, &maxp[..length])?), Err(FontPreflightError::TableData(MAXP)));
        }
        for version in [0u32, 0x0000_5000, 0x0001_0001, 0x0002_0000] {
            let mut damaged = maxp.to_vec();
            damaged[..4].copy_from_slice(&version.to_be_bytes());
            assert_eq!(preflight_font(&with_table(&good, MAXP, &damaged)?), Err(FontPreflightError::TableData(MAXP)));
        }
        let mut padded = maxp.to_vec();
        padded.extend_from_slice(&[0; 4]);
        assert!(preflight_font(&with_table(&good, MAXP, &padded)?).is_ok());

        for tag in [Tag::new(b"CFF "), Tag::new(b"CFF2")] {
            let mut builder = FontBuilder::new();
            for record in font.table_directory().table_records() {
                let data = font.table_data(record.tag()).ok_or("missing table data")?;
                builder.add_raw(record.tag(), data.as_bytes().to_vec());
            }
            // Empty outlines isolate maxp validation: a valid maxp reaches this later diagnostic.
            builder.add_raw(tag, Vec::new());
            let cff = builder.build();
            for damaged in [&maxp[..5], &maxp[..6], maxp] {
                assert_eq!(preflight_font(&with_table(&cff, MAXP, damaged)?), Err(FontPreflightError::TableData(MAXP)));
            }
            let mut compact = vec![0, 0, 0x50, 0, 0, 3];
            for length in [6, 10] {
                compact.resize(length, 0);
                assert_eq!(preflight_font(&with_table(&cff, MAXP, &compact)?), Err(FontPreflightError::TableData(tag)));
            }
            for version in [0u32, 0x0000_5001, 0x0002_0000] {
                compact[..4].copy_from_slice(&version.to_be_bytes());
                assert_eq!(preflight_font(&with_table(&cff, MAXP, &compact)?), Err(FontPreflightError::TableData(MAXP)));
            }
            compact[..4].copy_from_slice(&0x0000_5000u32.to_be_bytes());
            assert_eq!(preflight_font(&with_table(&cff, MAXP, &compact[..5])?), Err(FontPreflightError::TableData(MAXP)));
        }
        Ok(())
    }

    #[test]
    fn bounds_name_storage_and_strings_in_both_versions() -> Result<(), String> {
        let good = standalone(Some(LOCATIONS))?;
        // One name at storage offset zero; version 1 also shares it with a language tag.
        let version_zero = vec![0, 0, 0, 1, 0, 18, 0, 3, 0, 1, 4, 9, 0, 1, 0, 2, 0, 0, 0, 65];
        let mut version_one = version_zero[..18].to_vec();
        version_one[1] = 1;
        version_one[5] = 24;
        version_one[15] = 4;
        version_one.extend_from_slice(&[0, 1, 0, 4, 0, 0, 0, 101, 0, 110]);
        let mut no_tags = version_one[..18].to_vec();
        no_tags[5] = 20;
        no_tags[15] = 2;
        no_tags.extend_from_slice(&[0, 0, 0, 65]);
        for valid in [&version_zero, &version_one, &no_tags] {
            assert!(preflight_font(&with_table(&good, NAME, valid)?).is_ok());
        }
        for valid in [&version_zero, &version_one] {
            for (field, value) in [(4, 0u16), (4, 0xffff), (14, 0xffff), (16, 2), (16, 0xffff)] {
                let mut damaged = valid.clone();
                damaged[field..field + 2].copy_from_slice(&value.to_be_bytes());
                assert_eq!(preflight_font(&with_table(&good, NAME, &damaged)?), Err(FontPreflightError::TableData(NAME)));
            }
            // Even an empty string cannot make an out-of-table storage offset valid.
            let mut damaged = valid.clone();
            damaged[4..6].copy_from_slice(&u16::MAX.to_be_bytes());
            damaged[14..16].copy_from_slice(&0u16.to_be_bytes());
            assert_eq!(preflight_font(&with_table(&good, NAME, &damaged)?), Err(FontPreflightError::TableData(NAME)));
        }
        for (field, value) in [(18, 2u16), (20, 6), (22, 2)] {
            let mut damaged = version_one.clone();
            damaged[field..field + 2].copy_from_slice(&value.to_be_bytes());
            assert_eq!(preflight_font(&with_table(&good, NAME, &damaged)?), Err(FontPreflightError::TableData(NAME)));
        }
        Ok(())
    }
}
