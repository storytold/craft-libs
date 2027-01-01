//! Bounded nominal character coverage for a font file selected in a font browser.

use std::borrow::Cow;

use skrifa::raw::{CollectionRef, TableProvider};
use skrifa::{FontRef, Tag};

use crate::preflight::{check_cmap_records, check_horizontal_metrics, check_standalone_directory, nominal_mappings};
use crate::{
    FontCollectionReadError, FontMapping, FontPreflightError, MAX_FILE_BYTES, Woff2BoundedDecodeError, WoffDecodeError, decode_woff,
    decode_woff2_bounded, list_collection_faces,
};

/// Nominal Unicode coverage of one selected physical font face at its default variation location.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct FontCharacterCoverage {
    /// Zero for a standalone font, or the selected physical face index in a collection.
    pub face_index: u32,
    /// The units per em used for the default advances.
    pub units_per_em: u16,
    /// Mapped Unicode characters and their default horizontal advances, ordered by code point.
    /// The shared enumeration limit is 131,072 mappings. Outline availability is checked when importing outlines.
    pub mappings: Vec<FontMapping>,
    /// The mapping limit was reached, the font uses a symbol encoding or some nominal mappings are unreadable by the text reader.
    pub coverage_partial: bool,
}

/// Why the nominal character coverage of a font face could not be read.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum FontCoverageError {
    #[error("Choose a TTF, OTF, TTC, OTC, WOFF or WOFF2 font.")]
    UnsupportedFormat,
    #[error("The font exceeds the input or decoded size limit.")]
    TooLarge,
    #[error("The requested font face is not in this file.")]
    FaceIndex,
    #[error(transparent)]
    Collection(#[from] FontCollectionReadError),
    #[error(transparent)]
    Font(#[from] FontPreflightError),
    #[error(transparent)]
    Woff(#[from] WoffDecodeError),
    #[error(transparent)]
    Woff2(#[from] Woff2BoundedDecodeError),
}

/// Read a face's nominal Unicode mappings for browsing and choosing characters. The caller's byte limit applies
/// to both the input and the decoded font, capped by the font store's limit. The selected cmap and horizontal metrics
/// are validated, using the same bounded enumeration as binary inspection, without checking every outline or installing fonts.
pub fn font_character_coverage(bytes: &[u8], face_index: u32, max_bytes: usize) -> Result<FontCharacterCoverage, FontCoverageError> {
    use FontCoverageError::{FaceIndex, TooLarge, UnsupportedFormat};
    use FontPreflightError::{Directory, TableData};

    let limit = max_bytes.min(MAX_FILE_BYTES as usize);
    if bytes.len() > limit {
        return Err(TooLarge);
    }
    let sfnt = match bytes.get(..4) {
        Some(b"\0\x01\0\0" | b"true" | b"OTTO" | b"ttcf") => Cow::Borrowed(bytes),
        Some(b"wOFF") => Cow::Owned(decode_woff(bytes, limit)?),
        Some(b"wOF2") => Cow::Owned(decode_woff2_bounded(bytes, limit)?),
        _ => return Err(UnsupportedFormat),
    };
    if sfnt.len() > limit {
        return Err(TooLarge);
    }
    let font = if sfnt.starts_with(b"ttcf") {
        let faces = list_collection_faces(&sfnt)?;
        if faces.get(face_index as usize).is_none() {
            return Err(FaceIndex);
        }
        CollectionRef::new(&sfnt).map_err(|_| Directory)?.get(face_index).map_err(|_| Directory)?
    } else {
        if face_index != 0 {
            return Err(FaceIndex);
        }
        let font = FontRef::new(&sfnt).map_err(|_| Directory)?;
        check_standalone_directory(&font, sfnt.len())?;
        font
    };
    let glyphs = font.maxp().map_err(|_| TableData(Tag::new(b"maxp")))?.num_glyphs();
    let units_per_em = font.head().map_err(|_| TableData(Tag::new(b"head")))?.units_per_em();
    if !(16..=16_384).contains(&units_per_em) {
        return Err(TableData(Tag::new(b"head")).into());
    }
    check_cmap_records(&font, glyphs)?;
    check_horizontal_metrics(&font, glyphs)?;
    let (mappings, coverage_partial) = nominal_mappings(&font, glyphs)?;
    Ok(FontCharacterCoverage { face_index, units_per_em, mappings, coverage_partial })
}
