use std::collections::{BTreeMap, BTreeSet};

use skrifa::raw::tables::compute_checksum;
use skrifa::raw::{CollectionRef, TableProvider};
use skrifa::{FontRef, Tag};

use crate::preflight::inspection_name;
use crate::{FontBinaryFormat, MAX_FILE_BYTES};

const MAX_COLLECTION_FACES: u32 = 256;
// Shared table offsets may cause each face to scan the same records. Count them each time.
const MAX_COLLECTION_RECORDS: usize = 1 << 18;
const MAX_COLLECTION_NAME_BYTES: usize = 16 << 20;

/// A physical face in a TTC or OTC file, in collection directory order.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct FontCollectionFace {
    /// The zero-based index used when reading this face's tables and outlines.
    pub index: u32,
    /// English or first readable typographic family, falling back to the legacy family name.
    pub family: Option<String>,
    /// English or first readable typographic subfamily, falling back to the legacy subfamily name.
    pub style: Option<String>,
    /// Whether the family or style could not be read completely.
    pub names_partial: bool,
    /// The supported outline format indicated by the tables, if present. This is a listing of
    /// available faces, rather than a structural preflight or a guarantee of importability.
    pub sfnt_format: Option<FontBinaryFormat>,
}

/// Why a collection's physical faces could not be listed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum FontCollectionReadError {
    /// The collection header or a face's table directory cannot be read.
    #[error("Choose a TTC or OTC file with readable face directories.")]
    InvalidCollection,
    /// The collection exceeds the shared font-file size limit.
    #[error("The font collection exceeds the size limit.")]
    TooLarge,
    /// The collection exceeds the face or record work limit.
    #[error("The font collection has too many faces or too much name data to list.")]
    TooComplex,
}

/// List the physical faces of a TTC or OTC directly from its bytes without installing fonts,
/// expanding named variation instances or reading glyph outlines. Reject a malformed directory
/// or a collection that exceeds the listing's limits rather than silently dropping face indices.
pub fn list_collection_faces(bytes: &[u8]) -> Result<Vec<FontCollectionFace>, FontCollectionReadError> {
    use FontCollectionReadError::{InvalidCollection, TooComplex, TooLarge};

    if bytes.len() as u64 > MAX_FILE_BYTES {
        return Err(TooLarge);
    }
    if !matches!(bytes.get(4..8), Some(b"\0\x01\0\0" | b"\0\x02\0\0")) {
        return Err(InvalidCollection);
    }
    let collection = CollectionRef::new(bytes).map_err(|_| InvalidCollection)?;
    if collection.is_empty() {
        return Err(InvalidCollection);
    }
    if collection.len() > MAX_COLLECTION_FACES {
        return Err(TooComplex);
    }
    let mut remaining = MAX_COLLECTION_RECORDS;
    let mut name_bytes = MAX_COLLECTION_NAME_BYTES;
    let mut faces = Vec::with_capacity(collection.len() as usize);
    for index in 0..collection.len() {
        let font = collection.get(index).map_err(|_| InvalidCollection)?;
        let directory = font.table_directory();
        let records = directory.table_records();
        if usize::from(directory.num_tables()) != records.len() {
            return Err(InvalidCollection);
        }
        remaining = remaining.checked_sub(records.len()).ok_or(TooComplex)?;
        let mut tags = BTreeSet::new();
        for record in records {
            let offset = record.offset() as usize;
            let end = offset.checked_add(record.length() as usize).ok_or(InvalidCollection)?;
            // Collection offsets are absolute and table bytes may be shared across faces.
            if end > bytes.len() || !tags.insert(record.tag()) {
                return Err(InvalidCollection);
            }
        }
        let names = font.name().ok();
        remaining = remaining.checked_sub(names.as_ref().map_or(0, |table| table.name_record().len())).ok_or(TooComplex)?;
        if let Some(table) = &names {
            // A font can repeat long strings across records and multiple faces. Account for
            // each reference the shared name reader may decode, including legacy fallbacks.
            for record in table.name_record().iter().filter(|record| matches!(record.name_id().to_u16(), 1 | 2 | 16 | 17)) {
                name_bytes = name_bytes.checked_sub(usize::from(record.length())).ok_or(TooComplex)?;
            }
        }
        let mut names_partial = names.is_none();
        let mut name = |id| inspection_name(&font, id, &mut names_partial);
        let family = name(16).or_else(|| name(1));
        let style = name(17).or_else(|| name(2));
        names_partial |= family.is_none() || style.is_none();
        let has = |tag| font.table_data(Tag::new(tag)).is_some_and(|table| !table.is_empty());
        let sfnt_format = match directory.sfnt_version() {
            0x0001_0000 | 0x7472_7565 if font.table_data(Tag::new(b"glyf")).is_some() && has(b"loca") => Some(FontBinaryFormat::TrueType),
            0x4f54_544f if has(b"CFF ") || has(b"CFF2") => Some(FontBinaryFormat::OpenTypeCff),
            _ => None,
        };
        faces.push(FontCollectionFace { index, family, style, names_partial, sfnt_format });
    }
    Ok(faces)
}

const HEADER_BYTES: usize = 12;
const RECORD_BYTES: usize = 16;
const HEAD: Tag = Tag::new(b"head");
const SIGNATURE: Tag = Tag::new(b"DSIG");
const REQUIRED: [Tag; 8] =
    [Tag::new(b"cmap"), HEAD, Tag::new(b"hhea"), Tag::new(b"hmtx"), Tag::new(b"maxp"), Tag::new(b"name"), Tag::new(b"OS/2"), Tag::new(b"post")];
type Tables<'a> = BTreeMap<Tag, &'a [u8]>;

/// Why standalone OpenType faces could not be written as a font collection.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum FontCollectionError {
    /// A supplied face has an unreadable or incomplete OpenType table directory.
    #[error("Choose standalone OpenType fonts with readable table directories.")]
    InvalidFace,
    /// The collection exceeds the caller's byte limit or the format's offsets.
    #[error("The font collection exceeds the size limit.")]
    TooLarge,
    /// No fonts were supplied.
    #[error("Choose at least one font for the collection.")]
    Empty,
}

fn read_face(data: &[u8]) -> Result<(u32, Tables<'_>), FontCollectionError> {
    use FontCollectionError::InvalidFace;

    let font = FontRef::new(data).map_err(|_| InvalidFace)?;
    let directory = font.table_directory();
    let records = directory.table_records();
    let version = directory.sfnt_version();
    if directory.num_tables() as usize != records.len() || !matches!(version, 0x0001_0000 | 0x4f54_544f) {
        return Err(InvalidFace);
    }
    let mut tables = BTreeMap::new();
    for record in records.iter().filter(|entry| entry.tag() != SIGNATURE) {
        let start = record.offset() as usize;
        let end = start.checked_add(record.length() as usize).ok_or(InvalidFace)?;
        if start < HEADER_BYTES + records.len() * RECORD_BYTES || !start.is_multiple_of(4) {
            return Err(InvalidFace);
        }
        let table = data.get(start..end).ok_or(InvalidFace)?;
        if tables.insert(record.tag(), table).is_some() {
            return Err(InvalidFace);
        }
    }
    let has = |tag| tables.get(&tag).is_some_and(|table| !table.is_empty());
    let outlines = match version {
        0x0001_0000 => tables.contains_key(&Tag::new(b"glyf")) && has(Tag::new(b"loca")),
        _ => has(Tag::new(b"CFF ")) || has(Tag::new(b"CFF2")),
    };
    if !outlines || !REQUIRED.into_iter().all(has) || !tables.get(&HEAD).is_some_and(|table| table.len() >= 54) || tables.len() > 4095 {
        return Err(InvalidFace);
    }
    Ok((version, tables))
}

/// Write an unsigned TTC or OTC collection from standalone TrueType or CFF faces in input order.
/// Each face needs the required OpenType tables and tables for its outline flavor. The payloads
/// are copied as supplied. Identical tables are shared where possible. Face identity tables remain
/// separate, and face signatures are discarded because table locations change.
pub fn encode_font_collection(faces: &[&[u8]], max_bytes: usize) -> Result<Vec<u8>, FontCollectionError> {
    use FontCollectionError::{Empty, TooLarge};

    if faces.is_empty() {
        return Err(Empty);
    }
    let limit = max_bytes.min(u32::MAX as usize);
    let header_end = HEADER_BYTES.checked_add(faces.len().checked_mul(4).ok_or(TooLarge)?).filter(|end| *end <= limit).ok_or(TooLarge)?;
    let mut directories = Vec::new();
    let mut directory_end = header_end;
    for &data in faces {
        let (version, tables) = read_face(data)?;
        let end = directory_end.checked_add(HEADER_BYTES + RECORD_BYTES * tables.len()).filter(|end| *end <= limit).ok_or(TooLarge)?;
        directories.push((version, directory_end, tables));
        directory_end = end;
    }

    let mut payloads = Vec::new();
    let mut total = directory_end;
    let mut shared = BTreeMap::new();
    let mut out = Vec::new();
    out.try_reserve_exact(directory_end).map_err(|_| TooLarge)?;
    out.extend_from_slice(b"ttcf");
    out.extend_from_slice(&0x0001_0000_u32.to_be_bytes());
    out.extend_from_slice(&u32::try_from(directories.len()).map_err(|_| TooLarge)?.to_be_bytes());
    for (_, start, _) in &directories {
        out.extend_from_slice(&(*start as u32).to_be_bytes());
    }
    for (version, _, tables) in directories {
        let count = tables.len();
        let power = count.ilog2();
        let search_range = 16 << power;
        out.extend_from_slice(&version.to_be_bytes());
        for field in [count, search_range, power as usize, count * 16 - search_range] {
            out.extend_from_slice(&(field as u16).to_be_bytes());
        }
        for (tag, data) in tables {
            let identity = [HEAD, Tag::new(b"name"), Tag::new(b"cmap"), Tag::new(b"OS/2")].contains(&tag);
            let reused = if identity { None } else { shared.get(&(tag, data)).copied() };
            let (start, checksum) = if let Some(record) = reused {
                record
            } else {
                let start = total;
                let padded = data.len().checked_next_multiple_of(4).ok_or(TooLarge)?;
                total = total.checked_add(padded).filter(|end| *end <= limit).ok_or(TooLarge)?;
                let checksum =
                    if tag == HEAD { compute_checksum(&data[..8]).wrapping_add(compute_checksum(&data[12..])) } else { compute_checksum(data) };
                payloads.push((start, data, tag == HEAD));
                if !identity {
                    shared.insert((tag, data), (start, checksum));
                }
                (start, checksum)
            };
            out.extend_from_slice(&tag.to_be_bytes());
            out.extend_from_slice(&checksum.to_be_bytes());
            out.extend_from_slice(&(start as u32).to_be_bytes());
            out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        }
    }

    out.try_reserve_exact(total - directory_end).map_err(|_| TooLarge)?;
    out.resize(total, 0);
    for (start, data, head) in payloads {
        let table = &mut out[start..start + data.len()];
        table.copy_from_slice(data);
        if head {
            table[8..12].fill(0);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use write_fonts::FontBuilder;
    use write_fonts::tables::head::Head;
    use write_fonts::tables::name::{Name, NameRecord};
    use write_fonts::types::NameId;

    fn named_face(records: Vec<NameRecord>) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
        let fixture = include_bytes!("../../fonts-build/tests/fixture/subset/Tiny-glyf.ttf");
        let original = FontRef::new(fixture)?;
        let mut builder = FontBuilder::new();
        for record in original.table_directory().table_records() {
            let tag = record.tag();
            if tag != Tag::new(b"name") {
                builder.add_raw(tag, original.table_data(tag).ok_or("Missing fixture table")?.as_bytes().to_vec());
            }
        }
        builder.add_table(&Name::new(records))?;
        Ok(builder.build())
    }

    fn face(style: &str) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
        named_face(vec![NameRecord::new(3, 1, 0x409, NameId::SUBFAMILY_NAME, style.to_owned().into())])
    }

    #[test]
    fn lists_physical_faces_in_directory_order_with_bounded_names() -> Result<(), Box<dyn std::error::Error>> {
        let regular = named_face(vec![
            NameRecord::new(3, 1, 0x409, NameId::new(1), "Legacy Family".to_owned().into()),
            NameRecord::new(3, 1, 0x409, NameId::new(2), "Legacy Style".to_owned().into()),
            NameRecord::new(3, 1, 0x409, NameId::new(16), "Typographic Family".to_owned().into()),
            NameRecord::new(3, 1, 0x409, NameId::new(17), "Regular".to_owned().into()),
        ])?;
        let bold = face("Bold")?;
        let long = face(&"x".repeat(257))?;
        let packed = encode_font_collection(&[&regular, &bold, &long], 8192)?;
        let faces = list_collection_faces(&packed)?;
        assert_eq!(
            faces.iter().map(|face| (face.index, face.style.as_deref())).collect::<Vec<_>>(),
            [(0, Some("Regular")), (1, Some("Bold")), (2, None)]
        );
        assert_eq!(faces[0].family.as_deref(), Some("Typographic Family"));
        assert!(!faces[0].names_partial);
        assert!(faces[1..].iter().all(|face| face.family.is_none() && face.names_partial));
        assert!(faces.iter().all(|face| face.sfnt_format == Some(FontBinaryFormat::TrueType)));

        assert_eq!(list_collection_faces(&regular), Err(FontCollectionReadError::InvalidCollection));
        let mut malformed = packed.clone();
        malformed[16..20].copy_from_slice(&u32::MAX.to_be_bytes());
        assert_eq!(list_collection_faces(&malformed), Err(FontCollectionReadError::InvalidCollection));
        let mut unsupported_version = packed;
        unsupported_version[4..8].copy_from_slice(&0x0003_0000_u32.to_be_bytes());
        assert_eq!(list_collection_faces(&unsupported_version), Err(FontCollectionReadError::InvalidCollection));

        let mut too_many = Vec::from(&b"ttcf\0\x01\0\0"[..]);
        too_many.extend_from_slice(&(MAX_COLLECTION_FACES + 1).to_be_bytes());
        too_many.resize(12 + (MAX_COLLECTION_FACES as usize + 1) * 4, 0);
        assert_eq!(list_collection_faces(&too_many), Err(FontCollectionReadError::TooComplex));
        Ok(())
    }

    #[test]
    fn a_collection_charges_repeated_name_data_to_its_work_limit() -> Result<(), Box<dyn std::error::Error>> {
        let mut regular = named_face(vec![
            NameRecord::new(3, 1, 0x409, NameId::new(1), "Family".to_owned().into()),
            NameRecord::new(3, 1, 0x409, NameId::new(2), "Regular".to_owned().into()),
        ])?;
        let font = FontRef::new(&regular)?;
        let offset =
            font.table_directory().table_records().iter().find(|record| record.tag() == Tag::new(b"name")).ok_or("Missing name table")?.offset();
        // Two records claim long strings. Their actual storage is short, but scanning their
        // claimed lengths on all the collection faces must still count against the work limit.
        for record in 0..2 {
            let length = offset as usize + 6 + 12 * record + 8;
            regular[length..length + 2].copy_from_slice(&u16::MAX.to_be_bytes());
        }
        let sources = vec![regular.as_slice(); MAX_COLLECTION_FACES as usize];
        let packed = encode_font_collection(&sources, 1 << 20)?;
        assert_eq!(list_collection_faces(&packed), Err(FontCollectionReadError::TooComplex));
        Ok(())
    }

    #[test]
    fn collection_listing_rejects_duplicate_table_tags_in_any_face() -> Result<(), Box<dyn std::error::Error>> {
        let regular = face("Regular")?;
        let bold = face("Bold")?;
        let packed = encode_font_collection(&[&regular, &bold], 8192)?;
        assert_eq!(list_collection_faces(&packed)?.len(), 2);
        for index in 0..2 {
            let mut malformed = packed.clone();
            let offset = HEADER_BYTES + index * 4;
            let directory = u32::from_be_bytes(malformed[offset..offset + 4].try_into()?) as usize;
            let count = usize::from(u16::from_be_bytes(malformed[directory + 4..directory + 6].try_into()?));
            let records = directory + HEADER_BYTES;
            let last_tag = records + (count - 1) * RECORD_BYTES;
            malformed.copy_within(records..records + 4, last_tag);
            assert_eq!(list_collection_faces(&malformed), Err(FontCollectionReadError::InvalidCollection), "face {index}");
        }
        Ok(())
    }

    #[test]
    fn collection_listing_rejects_out_of_file_table_records() -> Result<(), Box<dyn std::error::Error>> {
        let regular = face("Regular")?;
        let cff: &[u8] = include_bytes!("../../font-subset/tests/data/notosanscjk/NotoSansCJKsc-test.otf");
        let packed = encode_font_collection(&[&regular, cff], 64 << 10)?;
        let collection = CollectionRef::new(&packed)?;
        for (index, tag) in [(0, b"name"), (0, b"glyf"), (0, b"loca"), (0, b"head"), (1, b"CFF ")] {
            let font = collection.get(index)?;
            let record =
                font.table_directory().table_records().iter().position(|record| record.tag() == Tag::new(tag)).ok_or("Missing fixture table")?;
            let offset = HEADER_BYTES + index as usize * 4;
            let directory = u32::from_be_bytes(packed[offset..offset + 4].try_into()?) as usize;
            let entry = directory + HEADER_BYTES + record * RECORD_BYTES;
            for field in [8, 12] {
                let mut malformed = packed.clone();
                malformed[entry + field..entry + field + 4].copy_from_slice(&u32::MAX.to_be_bytes());
                assert_eq!(
                    list_collection_faces(&malformed),
                    Err(FontCollectionReadError::InvalidCollection),
                    "face {index}, {tag:?}, field {field}"
                );
            }
        }
        Ok(())
    }

    #[test]
    fn collection_listing_accepts_a_missing_name_table_as_partial() -> Result<(), Box<dyn std::error::Error>> {
        let regular = face("Regular")?;
        let mut packed = encode_font_collection(&[&regular], 4096)?;
        let font = CollectionRef::new(&packed)?.get(0)?;
        let records = font.table_directory().table_records();
        let count = records.len();
        let name = records.iter().position(|record| record.tag() == Tag::new(b"name")).ok_or("Missing fixture table")?;
        let directory = u32::from_be_bytes(packed[HEADER_BYTES..HEADER_BYTES + 4].try_into()?) as usize;
        let start = directory + HEADER_BYTES + name * RECORD_BYTES;
        let end = directory + HEADER_BYTES + count * RECORD_BYTES;
        packed.copy_within(start + RECORD_BYTES..end, start);
        packed[directory + 4..directory + 6].copy_from_slice(&u16::try_from(count - 1)?.to_be_bytes());
        let listed = list_collection_faces(&packed)?;
        assert_eq!(listed.len(), 1);
        assert!(listed[0].family.is_none() && listed[0].style.is_none() && listed[0].names_partial);
        assert_eq!(listed[0].sfnt_format, Some(FontBinaryFormat::TrueType));
        Ok(())
    }

    #[test]
    fn lists_truetype_faces_with_only_empty_glyphs() -> Result<(), Box<dyn std::error::Error>> {
        let regular = face("Regular")?;
        let original = FontRef::new(&regular)?;
        let mut builder = FontBuilder::new();
        for record in original.table_directory().table_records() {
            let tag = record.tag();
            let table = original.table_data(tag).ok_or("Missing fixture table")?;
            let bytes = match tag.to_be_bytes() {
                [b'g', b'l', b'y', b'f'] => Vec::new(),
                [b'l', b'o', b'c', b'a'] => vec![0; table.len()],
                _ => table.as_bytes().to_vec(),
            };
            builder.add_raw(tag, bytes);
        }
        let empty = builder.build();
        let packed = encode_font_collection(&[&empty], 4096)?;
        let listed = list_collection_faces(&packed)?;
        assert_eq!(listed[0].sfnt_format, Some(FontBinaryFormat::TrueType));
        Ok(())
    }

    #[test]
    fn lists_cff_faces_and_mixed_outline_collections() -> Result<(), Box<dyn std::error::Error>> {
        let cff: &[u8] = include_bytes!("../../font-subset/tests/data/notosanscjk/NotoSansCJKsc-test.otf");
        let truetype = face("Regular")?;
        let otc = encode_font_collection(&[cff, cff], 64 << 10)?;
        let faces = list_collection_faces(&otc)?;
        assert_eq!(faces.iter().map(|face| face.index).collect::<Vec<_>>(), [0, 1]);
        assert!(faces.iter().all(|face| {
            face.family.as_deref() == Some("Noto Sans CJK SC")
                && face.style.as_deref() == Some("Regular")
                && face.sfnt_format == Some(FontBinaryFormat::OpenTypeCff)
        }));

        let mixed = encode_font_collection(&[&truetype, cff], 64 << 10)?;
        let faces = list_collection_faces(&mixed)?;
        assert_eq!(faces[0].index, 0);
        assert_eq!(faces[0].sfnt_format, Some(FontBinaryFormat::TrueType));
        assert_eq!(faces[1].index, 1);
        assert_eq!(faces[1].sfnt_format, Some(FontBinaryFormat::OpenTypeCff));
        assert_eq!(faces[1].family.as_deref(), Some("Noto Sans CJK SC"));
        Ok(())
    }

    #[test]
    fn preserves_face_order_and_shares_only_reusable_tables() -> Result<(), Box<dyn std::error::Error>> {
        let regular = face("Regular")?;
        let bold = face("Bold")?;
        let packed = encode_font_collection(&[&regular, &bold], 4096)?;
        let collection = CollectionRef::new(&packed)?;
        assert_eq!(collection.len(), 2);
        let first = collection.get(0)?;
        let second = collection.get(1)?;
        let table = |font: &FontRef<'_>, tag| {
            font.table_directory().table_records().iter().find(|record| record.tag() == tag).map(|record| record.offset()).ok_or("Missing table")
        };
        let shared = Tag::new(b"glyf");
        let name = Tag::new(b"name");
        assert_eq!(table(&first, shared)?, table(&second, shared)?);
        assert_ne!(table(&first, name)?, table(&second, name)?);
        assert_eq!(
            first.table_data(name).ok_or("Missing Regular name")?.as_bytes(),
            FontRef::new(&regular)?.table_data(name).ok_or("Missing source name")?.as_bytes()
        );
        assert_eq!(
            second.table_data(name).ok_or("Missing Bold name")?.as_bytes(),
            FontRef::new(&bold)?.table_data(name).ok_or("Missing source name")?.as_bytes()
        );
        for font in [first, second] {
            let head_bytes = font.table_data(HEAD).ok_or("Missing head")?;
            let record = font.table_directory().table_records().iter().find(|record| record.tag() == HEAD).ok_or("Missing head record")?;
            assert_eq!(head_bytes.as_bytes()[8..12], [0; 4]);
            assert_eq!(record.checksum(), compute_checksum(head_bytes.as_bytes()));
        }
        assert_eq!(encode_font_collection(&[&regular, &bold], packed.len() - 1), Err(FontCollectionError::TooLarge));
        assert_eq!(encode_font_collection(&[&regular, &packed], 4096), Err(FontCollectionError::InvalidFace));
        let mut incomplete = FontBuilder::new();
        incomplete.add_table(&Head::default())?;
        assert_eq!(encode_font_collection(&[&incomplete.build()], 4096), Err(FontCollectionError::InvalidFace));
        Ok(())
    }
}
