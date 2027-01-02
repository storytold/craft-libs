//! Reading face records from font files: the table directory and the `name`, `OS/2` and `fvar`
//! tables, never the whole file.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use craft_font_info::authored_names::{published_language, windows_language};
use skrifa::MetadataProvider;
use skrifa::raw::tables::name::{Name, NameRecord};
use skrifa::raw::{FileRef, TableProvider};
use skrifa::string::{LocalizedString, StringId};

use crate::FontFileError;
use crate::confined::{self, Confinement, FoundIn};
use crate::saved::Identity;

/// Where a face comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Source {
    /// Installed on the system: a platform font folder or the platform's font service.
    System,
    /// The suite's font store ([`crate::font_store_dir`]).
    Store,
    /// A folder the app added ([`crate::Catalog::set_app_dirs`]).
    App,
    /// Bundled with the app and added as bytes.
    Bundled,
    /// Added by the user to this app.
    User,
    /// Embedded in, or shipped beside, an open document.
    Document,
}

/// A name in one language, from the font's `name` table.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalizedName {
    /// The record's BCP 47 language tag (`ja`, `zh-Hant`), when the font says.
    pub language: Option<String>,
    /// The name.
    pub name: String,
}

/// The face's glyph representation, preferring the first of its outline tables found.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Outlines {
    /// `glyf` table.
    TrueType,
    /// `CFF ` table.
    Cff,
    /// `CFF2` table.
    Cff2,
    /// `VARC` table (composite variable glyphs).
    Composite,
    /// A face without outlines that provides color bitmap strikes for an app that supports them.
    ColorBitmap,
}

impl Outlines {
    /// The outlines of a face that has the tables `has` reports, in the order of the outline
    /// tables: `glyf`, `CFF `, `CFF2`, `VARC`. Returns `None` when it has none. Default catalog
    /// discovery only includes faces with outlines in these tables.
    pub(crate) fn of(has: impl Fn(&[u8; 4]) -> bool) -> Option<Self> {
        [(b"glyf", Self::TrueType), (b"CFF ", Self::Cff), (b"CFF2", Self::Cff2), (b"VARC", Self::Composite)]
            .into_iter()
            .find_map(|(tag, kind)| has(tag).then_some(kind))
    }
}

/// One face of an installed or added font: one face of a file, or one named instance of a
/// variable font.
#[derive(Clone, Debug, PartialEq)]
pub struct FaceInfo {
    /// The family: the typographic family name (name ID 16), else the family name (ID 1), in
    /// English when the font has an English record.
    pub family: String,
    /// The style: the typographic subfamily (ID 17), else the subfamily (ID 2), else `Regular`.
    /// A named instance's subfamily name.
    pub style: String,
    /// The legacy family name (ID 1) when it differs from [`FaceInfo::family`] (`Roboto Light`
    /// in the family `Roboto`).
    pub legacy_family: Option<String>,
    /// The legacy style (ID 2) that goes with [`FaceInfo::legacy_family`].
    pub legacy_style: Option<String>,
    /// The family's names in other languages (`ヒラギノ角ゴシック`), the typographic ones first. A name that two
    /// languages share is listed for each, and so is a name equal to [`FaceInfo::family`] in a language other than
    /// English.
    pub localized_families: Vec<LocalizedName>,
    /// The full name (ID 4) of the face itself; `None` for a named instance.
    pub full_name: Option<String>,
    /// The PostScript name (ID 6, or a named instance's own), as PDF and other documents name fonts.
    pub postscript_name: Option<String>,
    /// The weight, 1 to 1000 (400 regular, 700 bold): `usWeightClass`, a named instance's `wght`,
    /// else the weight the style name implies.
    pub weight: f32,
    /// The width as a percentage of normal (100; 75 condensed, 125 expanded): `usWidthClass`, a
    /// named instance's `wdth`, else the width the style name implies.
    pub width: f32,
    /// Italic or oblique.
    pub italic: bool,
    /// A named instance's axis settings (tag, user units); empty for the face itself.
    pub variations: Vec<([u8; 4], f32)>,
    /// The face has variation axes.
    pub variable: bool,
    /// The kind of glyphs the face draws.
    pub outlines: Outlines,
    /// The OS/2 `fsType` embedding permissions (0 without an OS/2 table).
    pub fs_type: u16,
    /// The OS/2 code page bits (`ulCodePageRange1`, `ulCodePageRange2`).
    pub code_pages: [u32; 2],
    /// The OS/2 `usWeightClass` as the file states it; `None` without an OS/2 table. A named instance has its file's.
    pub weight_class: Option<u16>,
    /// The OS/2 `sFamilyClass` (high byte: the IBM class; 0 without an OS/2 table).
    pub family_class: i16,
    /// The OS/2 PANOSE digits (all 0 without an OS/2 table).
    pub panose: [u8; 10],
    /// The `post` table marks the face fixed-pitch.
    pub fixed_pitch: bool,
    /// The file the face is in; `None` for a face added as bytes.
    pub path: Option<PathBuf>,
    /// The size in bytes of the file when it was scanned; `None` for a face added as bytes. A caller that draws with the
    /// face checks it before loading, so no file system read happens while it paints.
    pub file_bytes: Option<u64>,
    /// The face's number in its file: its index in a collection (0 in a single font), or for a
    /// Mac suitcase font the number of its `sfnt` resource.
    pub index: u32,
    /// Where it comes from.
    pub source: Source,
    /// For a face added as bytes: which of the catalog's added blobs holds it.
    pub(crate) blob: Option<u64>,
    pub(crate) indexed_stamp: IndexedStamp,
    /// The platform does not list the face as available ([`FaceInfo::is_hidden`]).
    pub(crate) hidden: bool,
    /// The confined folders its file was found in, which it is read from.
    pub(crate) found_in: FoundIn,
}

impl FaceInfo {
    /// Whether the platform leaves the face out of its list of available fonts: a face the scan found in a
    /// font folder that no complete lister named ([`crate::Catalog::with_complete_lister`]). Font lists leave
    /// it out ([`crate::Catalog::listed_families`]), while lookups by name still find it.
    pub fn is_hidden(&self) -> bool {
        self.hidden
    }

    /// A number that changes when the face's file is saved again (its size or modification time), as the catalog
    /// last read the file; `None` for a face added as bytes or one whose file the catalog has no record of.
    pub fn file_revision(&self) -> Option<u64> {
        self.indexed_stamp.observed()
    }

    /// Opens the face's file, for a caller that reads it itself in place of [`crate::Catalog::load`]. Opening
    /// [`FaceInfo::path`] again can give another file than the scan found. This gives the file only when what was opened
    /// is a regular file and, for a face found in a confined folder ([`crate::Catalog::set_confined_dirs`]), one inside a
    /// confined folder. It doesn't wait for a writer when the path names a FIFO. A Mac suitcase font's own data is empty:
    /// its fonts are in the resource fork, which [`crate::Catalog::load`] and [`FaceInfo::read_suitcase_fonts`] read.
    ///
    /// # Errors
    ///
    /// [`FontFileError::Gone`] for a face added as bytes, [`FontFileError::NotAFont`] when the path names something
    /// other than a regular file, and [`FontFileError::Io`] when the file can't be opened, or is outside the confined
    /// folders (`PermissionDenied`).
    pub fn open_file(&self) -> Result<std::fs::File, FontFileError> {
        let path = self.path.as_deref().filter(|_| self.blob.is_none()).ok_or(FontFileError::Gone)?;
        confined::open_font(path, self.confinement())
    }

    /// Every font of the Mac suitcase font the face is in, as [`crate::read_suitcase_fonts`] reads them: this face's is at
    /// [`FaceInfo::index`]. The opened file and its resource fork are checked as [`FaceInfo::open_file`] checks a file.
    /// Empty when the file isn't a suitcase, and off macOS.
    ///
    /// # Errors
    ///
    /// [`FaceInfo::open_file`]'s, and [`FontFileError::Io`] when the resource fork can't be read, or is outside the confined
    /// folders (`PermissionDenied`).
    pub fn read_suitcase_fonts(&self) -> Result<Vec<Vec<u8>>, FontFileError> {
        let meta = self.open_file()?.metadata()?;
        let path = self.path.as_deref().ok_or(FontFileError::Gone)?;
        if !crate::suitcase::check_suitcase_of(path, &meta)? {
            return Ok(Vec::new());
        }
        Ok(crate::suitcase::read_fonts(path, self.confinement())?)
    }

    /// Whether the scan found the face's file in a confined folder ([`crate::Catalog::set_confined_dirs`]). Such a face
    /// and one of the same path that isn't confined, as [`crate::Catalog::add_file`] adds, can be of different files, so
    /// a caller that keeps what it read by path keeps the two apart.
    pub fn is_confined(&self) -> bool {
        self.confinement().is_some()
    }

    pub(crate) fn confinement(&self) -> Option<&Confinement> {
        self.found_in.0.as_ref()
    }

    /// Whether the face's file is still the one the catalog read the face from (its size and modification time), so
    /// what a caller has just read from the file belongs to this face. Looks at the file's metadata. True for a face
    /// added as bytes; false when the file is gone, or when it changed while the catalog read it.
    pub fn is_file_current(&self) -> bool {
        let Some(path) = &self.path else { return true };
        self.indexed_stamp.for_fallback().is_some_and(|indexed| crate::catalog::FileStamp::now(path).is_some_and(|now| now.hash() == indexed))
    }
}

/// The file version recorded by the catalog. `FaceInfo` equality compares the face's metadata.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) enum IndexedStamp {
    #[default]
    Unknown,
    Changed(u64),
    Verified(u64),
}

impl IndexedStamp {
    pub(crate) fn observed(self) -> Option<u64> {
        match self {
            Self::Unknown => None,
            Self::Changed(stamp) | Self::Verified(stamp) => Some(stamp),
        }
    }

    pub(crate) fn for_fallback(self) -> Option<u64> {
        match self {
            Self::Verified(stamp) => Some(stamp),
            Self::Unknown | Self::Changed(_) => None,
        }
    }
}

impl PartialEq for IndexedStamp {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

/// A face record with the normalized names it answers to.
#[derive(Clone, Debug)]
pub(crate) struct Face {
    pub info: FaceInfo,
    pub keys: Keys,
    /// Whether it is in a font store file that the store's manifest doesn't list, such as an
    /// earlier build of a font that another program held open during the update.
    pub unlisted: bool,
    /// What was read of the font, when the system failed to read one of its tables, or its file's size, so the font can
    /// have more faces and the face other properties. A later scan that reads more of the font replaces its faces.
    pub partly_read: Option<Arc<PartRead>>,
}

/// What a read gave of a font that the system failed to read whole.
#[derive(Debug)]
pub(crate) struct PartRead {
    outlines: Outlines,
    tables: Vec<([u8; 4], Vec<u8>)>,
    /// The tables that the system failed to read.
    failed: Vec<[u8; 4]>,
    /// The file's size, when the system gave it.
    file_len: Option<u64>,
}

impl PartRead {
    /// The faces of the font, the one at `index` in the file at `path`.
    fn faces(self, index: u32, path: Option<&Path>, source: Source) -> Option<Vec<Face>> {
        let tables: Vec<(&[u8; 4], &[u8])> = self.tables.iter().map(|(tag, data)| (tag, data.as_slice())).collect();
        let font = sfnt_of(&tables)?;
        let mut faces = font_faces(&skrifa::FontRef::new(&font).ok()?, self.outlines, index, path, source);
        let file_len = self.file_len;
        let partly_read = (file_len.is_none() || !self.failed.is_empty()).then(|| Arc::new(self));
        for face in &mut faces {
            face.info.file_bytes = Some(file_len.unwrap_or_default());
            face.partly_read.clone_from(&partly_read);
        }
        Some(faces)
    }

    /// The faces of the font from this read and `later`, one of the same file that gave the face `like`; `None` when
    /// `later` read nothing that this one failed to read.
    pub fn joined(&self, later: &Self, like: &Face) -> Option<Vec<Face>> {
        // Also a table that `later` skipped, as over the size a scan reads, stays failed.
        let gives = |tag: &[u8; 4]| later.tables.iter().any(|(given, _)| given == tag);
        let failed: Vec<_> = self.failed.iter().copied().filter(|tag| !gives(tag)).collect();
        let file_len = self.file_len.or(later.file_len);
        if failed.len() == self.failed.len() && file_len == self.file_len {
            return None;
        }
        let mut tables = self.tables.clone();
        tables.extend(later.tables.iter().filter(|(tag, _)| self.failed.contains(tag)).cloned());
        let joined = Self { outlines: self.outlines, tables, failed, file_len };
        let mut faces = joined.faces(like.info.index, like.info.path.as_deref(), like.info.source)?;
        for face in &mut faces {
            face.info.indexed_stamp = like.info.indexed_stamp;
        }
        Some(faces)
    }
}

/// Every name a face answers to besides its family and style, normalized ([`norm`]).
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) struct Keys {
    /// Its family in every language, typographic else legacy.
    pub families: Vec<String>,
    /// Its style in every language, and a variable font's default instance's name.
    pub styles: Vec<String>,
    /// Legacy family and style pairs (`Hiragino Sans W3` / `Regular`), per language record.
    pub legacy: Vec<(String, String)>,
    pub full_names: Vec<String>,
    pub postscript: Vec<String>,
}

const MAX_AXES: usize = 64;
const MAX_INSTANCES: usize = 512;
/// The most faces read from a (possibly damaged) collection.
pub(crate) const MAX_FACES: u32 = 256;
/// The largest table the scan reads.
const MAX_TABLE: u32 = 1 << 20;

pub(crate) fn norm(s: &str) -> String {
    s.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

/// The weight a style name implies (400 when it names none).
pub fn style_weight(style: &str) -> f32 {
    const TABLE: &[(&str, f32)] = &[
        ("extralight", 200.0),
        ("ultralight", 200.0),
        ("semibold", 600.0),
        ("demibold", 600.0),
        ("extrabold", 800.0),
        ("ultrabold", 800.0),
        ("hairline", 100.0),
        ("thin", 100.0),
        ("light", 300.0),
        ("medium", 500.0),
        ("bold", 700.0),
        ("black", 900.0),
        ("heavy", 900.0),
    ];
    let s = norm(style);
    TABLE.iter().find(|(k, _)| s.contains(k)).map_or(400.0, |(_, w)| *w)
}

/// Whether a style name says italic or oblique.
pub fn style_italic(style: &str) -> bool {
    let s = norm(style);
    s.contains("italic") || s.contains("oblique") || s == "it"
}

/// The width a style name implies, in percent of normal (100 when it names none).
pub fn style_width(style: &str) -> f32 {
    const TABLE: &[(&str, f32)] = &[
        ("ultracondensed", 50.0),
        ("extracondensed", 62.5),
        ("semicondensed", 87.5),
        ("condensed", 75.0),
        ("narrow", 75.0),
        ("ultraexpanded", 200.0),
        ("extraexpanded", 150.0),
        ("semiexpanded", 112.5),
        ("expanded", 125.0),
        ("extended", 125.0),
        ("wide", 125.0),
    ];
    let s = norm(style);
    TABLE.iter().find(|(k, _)| s.contains(k)).map_or(100.0, |(_, w)| *w)
}

/// `usWidthClass` (1–9) as a percentage of normal.
fn width_class_percent(class: u16) -> Option<f32> {
    const PERCENT: [f32; 9] = [50.0, 62.5, 75.0, 87.5, 100.0, 112.5, 125.0, 150.0, 200.0];
    PERCENT.get(usize::from(class).checked_sub(1)?).copied()
}

/// The first of `ids` the font names: its best English string, else its first string (the order
/// skrifa's `english_or_first` prefers), skipping records that read as empty. At most
/// [`MAX_NAME_RECORDS`] records are decoded per ID, and past them one en-US record.
fn name(font: &skrifa::FontRef<'_>, ids: &[StringId]) -> Option<String> {
    ids.iter().find_map(|id| {
        let mut best: Option<(u8, String)> = None;
        // Records already read as empty, so records sharing their bytes and encoding are not
        // decoded again, and the number of records decoded, which is capped.
        let mut empty = std::collections::HashSet::new();
        let mut decoded = 0usize;
        for (language, record) in name_entries(font, *id) {
            let rank = match language.as_deref() {
                Some("en-US") => 4,
                Some("en") => 3,
                None => 2,
                // Any other language counts only as the first non-empty record.
                _ => 1,
            };
            // Decode a record only when it could beat the best so far: a hostile `name` table
            // may point thousands of records at the same huge string.
            if best.as_ref().is_some_and(|(b, _)| rank <= *b) {
                continue;
            }
            // A record with no bytes reads as empty without decoding, so it costs nothing and
            // does not count against the cap.
            if record.record.length() == 0 {
                continue;
            }
            let key = record.key();
            if empty.contains(&key) {
                continue;
            }
            // A hostile table can give each record its own overlapping long string. Past the cap
            // only the next en-US record is decoded: the one record skrifa's `english_or_first`
            // would read.
            let past_cap = decoded == MAX_NAME_RECORDS;
            if past_cap && rank < 4 {
                continue;
            }
            if past_cap {
                let text = record.text();
                if text.is_empty() {
                    break;
                }
                return Some(text);
            }
            decoded += 1;
            let text = record.text();
            if text.is_empty() {
                empty.insert(key);
                continue;
            }
            if rank == 4 {
                return Some(text);
            }
            best = Some((rank, text));
        }
        best.map(|(_, text)| text)
    })
}

/// One `name` record of a given name ID, not yet decoded.
struct NameEntry<'a> {
    table: Name<'a>,
    record: NameRecord,
}

impl NameEntry<'_> {
    /// What the record's text depends on: its platform, encoding and stored bytes.
    fn key(&self) -> (u16, u16, u32, u16) {
        (self.record.platform_id(), self.record.encoding_id(), self.record.string_offset().to_u32(), self.record.length())
    }

    /// The record's text. Unicode and Mac Roman records read through skrifa; records in the
    /// legacy Chinese, Japanese and Korean encodings ([`legacy_encoding`]) are decoded here,
    /// since skrifa reads them as empty (a Chinese font may name its Chinese family only in a
    /// GBK record). A record in any other encoding, or with bytes its encoding doesn't allow,
    /// reads as empty.
    fn text(&self) -> String {
        match legacy_encoding(self.record.platform_id(), self.record.encoding_id()) {
            Some(encoding) => {
                record_bytes(&self.table, &self.record).map(|bytes| decode_legacy(bytes, self.record.platform_id(), encoding)).unwrap_or_default()
            }
            None => LocalizedString::new(&self.table, &self.record).to_string(),
        }
    }
}

/// The records of name `id`, in table order, each as its BCP 47 language (when the font says)
/// and the record, whose text is decoded only on request ([`NameEntry::text`]).
fn name_entries<'a>(font: &skrifa::FontRef<'a>, id: StringId) -> impl Iterator<Item = (Option<String>, NameEntry<'a>)> {
    let table = font.name().ok();
    let records: &[NameRecord] = table.as_ref().map(|t| t.name_record()).unwrap_or_default();
    records.iter().filter(move |r| r.name_id() == id).filter_map(move |r| {
        let table = table.clone()?;
        let language = LocalizedString::new(&table, r).language().map(str::to_owned);
        Some((language, NameEntry { table, record: *r }))
    })
}

/// The records of name `id`, in table order, each as its BCP 47 language (when the font says)
/// and its decoded text. A Windows record whose language ID skrifa has no tag for has the tag
/// that is published for the ID. [`name`] takes such a record for one without a language, as
/// skrifa's `english_or_first` does.
fn name_records<'a>(font: &skrifa::FontRef<'a>, id: StringId) -> impl Iterator<Item = (Option<String>, String)> {
    name_entries(font, id).map(|(language, entry)| {
        let windows_id = (entry.record.platform_id() == 3).then_some(entry.record.language_id());
        let language = language.or_else(|| windows_id.and_then(windows_language).map(str::to_owned));
        (language, entry.text())
    })
}

/// The encoding of a name record in one of the legacy double-byte encodings, from its platform
/// and encoding IDs (OpenType `name` table: Macintosh 1, 2, 3 and 25; Windows 2 to 5). Johab
/// (Windows 6) has no decoder here and reads as empty, as before.
fn legacy_encoding(platform_id: u16, encoding_id: u16) -> Option<&'static encoding_rs::Encoding> {
    match (platform_id, encoding_id) {
        (1, 1) | (3, 2) => Some(encoding_rs::SHIFT_JIS),
        (1, 2) | (3, 4) => Some(encoding_rs::BIG5),
        (1, 3) | (3, 5) => Some(encoding_rs::EUC_KR),
        (1, 25) | (3, 3) => Some(encoding_rs::GBK),
        _ => None,
    }
}

/// The stored bytes of `record`; `None` when they lie outside the table.
fn record_bytes<'a>(table: &Name<'a>, record: &NameRecord) -> Option<&'a [u8]> {
    let start = usize::try_from(record.string_offset().to_u32()).ok()?;
    let end = start.checked_add(usize::from(record.length()))?;
    table.string_data().as_bytes().get(start..end)
}

/// The text of a legacy-encoded record on `platform`. Windows stores each character as a 16-bit
/// value, a single-byte character with a zero high byte, and some Windows records store the plain
/// byte string: a record with no zero byte is read as that string, any other as 16-bit codes, each
/// decoded on its own. No byte of a double-byte character is zero, so a code with a zero low byte,
/// apart from trailing zero padding, a code that does not decode on its own, or half a code gives no
/// name. Macintosh records store the plain byte string, read as stored apart from trailing
/// zero padding: a zero byte inside one is no character, so the record reads as empty rather than
/// joining the bytes around it into one. Empty when the bytes are not valid in `encoding`: a wrong
/// guess shows no name rather than a garbled one.
fn decode_legacy(bytes: &[u8], platform: u16, encoding: &'static encoding_rs::Encoding) -> String {
    let decode = |bytes: &[u8]| encoding.decode_without_bom_handling_and_without_replacement(bytes).map(|text| text.into_owned());
    if platform == 1 {
        let end = bytes.iter().rposition(|b| *b != 0).map_or(0, |i| i + 1);
        let text = &bytes[..end];
        if text.contains(&0) {
            return String::new();
        }
        return decode(text).unwrap_or_default();
    }
    if !bytes.contains(&0) {
        return decode(bytes).unwrap_or_default();
    }
    let (codes, rest) = bytes.as_chunks::<2>();
    if !rest.is_empty() {
        return String::new();
    }
    // Each code is decoded on its own, so a code holding half a character (a lone lead byte such
    // as 0081) gives no name instead of joining with the next code into a character.
    let end = codes.iter().rposition(|code| *code != [0, 0]).map_or(0, |i| i + 1);
    let mut text = String::with_capacity(end * 2);
    for &[high, low] in &codes[..end] {
        if low == 0 {
            return String::new();
        }
        let code = [high, low];
        let bytes = if high == 0 { &code[1..] } else { &code[..] };
        // A fresh decoder per code keeps the strict check, and the shared buffer saves a String per code.
        let mut decoder = encoding.new_decoder_without_bom_handling();
        let Some(room) = decoder.max_utf8_buffer_length_without_replacement(bytes.len()) else { return String::new() };
        text.reserve(room);
        let (result, _) = decoder.decode_to_string_without_replacement(bytes, &mut text, true);
        if !matches!(result, encoding_rs::DecoderResult::InputEmpty) {
            return String::new();
        }
    }
    text
}

/// Name records read per name ID. A font has one per platform and language, a few dozen at most;
/// a damaged or hostile `name` table can repeat a record tens of thousands of times.
const MAX_NAME_RECORDS: usize = 512;
/// Distinct strings, with their language, kept per name ID.
const MAX_NAMES: usize = 128;
/// Distinct legacy family and style pairs kept per face. The pairs are a product of two name
/// lists, so they get a budget of their own. Pairs past the cap are dropped in record order, so a
/// legacy family name that appears only in them gets no alias (intended: bounded work on hostile fonts).
const MAX_LEGACY_PAIRS: usize = 256;

/// Every distinct string of `id`, with its language, in the order the font lists them (at most
/// [`MAX_NAMES`], from the first [`MAX_NAME_RECORDS`] records).
fn localized(font: &skrifa::FontRef<'_>, id: StringId) -> Vec<(Option<String>, String)> {
    let mut out: Vec<(Option<String>, String)> = Vec::new();
    for entry in name_records(font, id).take(MAX_NAME_RECORDS) {
        if !entry.1.is_empty() && !out.contains(&entry) {
            out.push(entry);
            if out.len() == MAX_NAMES {
                break;
            }
        }
    }
    out
}

/// Every distinct non-empty string of `id`, ignoring language (at most [`MAX_NAMES`], from the
/// first [`MAX_NAME_RECORDS`] records), so many language tags sharing one text cannot crowd out another.
fn all_names(font: &skrifa::FontRef<'_>, id: StringId) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for (_, text) in name_records(font, id).take(MAX_NAME_RECORDS) {
        if !text.is_empty() && !out.contains(&text) {
            out.push(text);
            if out.len() == MAX_NAMES {
                break;
            }
        }
    }
    out
}

fn sort_dedup(v: &mut Vec<String>) {
    v.retain(|k| !k.is_empty());
    v.sort();
    v.dedup();
}

/// The language of a BCP 47 tag with the script it is written in, without the region: a font can tag its typographic
/// and legacy names with different regions of one language (`de-DE`, `de-AT`). A tag without a script has the one its
/// region writes (`sr-ME` is `latn`, `zh-HK` is `hant`), else the language's usual one, so `sr-RS` is the same as
/// `sr-Cyrl-RS`. The scripts are those of `craft_i18n::scripts` and `craft_i18n::han`, which the font picker reads the
/// interface language with. A name under a Windows language ID can have another language subtag ([`published_language`]),
/// so `no` counts as `nb`, and `nn` is a language of its own.
pub(crate) fn written_language(tag: &str) -> (String, String) {
    let mut subtags = tag.split(['-', '_']).map(str::to_ascii_lowercase);
    // The subtag of the tag gives the script: `ckb` is in Arabic script, and `ku` without a region in Latin.
    let language = subtags.next().unwrap_or_default();
    let published = published_language(&language).to_owned();
    // An extension or a private use (`zh-x-hant`) starts with a one-letter subtag and names no script or region.
    let rest: Vec<String> = subtags.take_while(|s| s.len() != 1).collect();
    let script = rest.iter().find(|s| s.len() == 4 && s.bytes().all(|b| b.is_ascii_alphabetic()));
    // `Hani` names Chinese characters without saying which forms, so the region still decides.
    let forms_open = |script: &str| script == "hani" && matches!(language.as_str(), "zh" | "yue" | "wuu");
    if let Some(script) = script.filter(|s| !forms_open(s)) {
        return (published, script.clone());
    }
    let region = rest.iter().find(|s| s.len() == 2).map_or("", String::as_str);
    let script = match (language.as_str(), region) {
        ("az", "iq" | "ir")
        | ("ha", "cm" | "sd")
        | ("kk", "af" | "cn" | "ir" | "mn")
        | ("ku", "iq" | "ir" | "lb")
        | ("ky", "cn")
        | ("ms", "cc")
        | ("pa" | "tg", "pk")
        | ("uz", "af") => "arab",
        ("az", "ru") | ("ku", "am" | "az" | "ge" | "tm") | ("ug", "kz" | "mn") | ("uz", "cn") => "cyrl",
        ("ky", "tr") | ("sr", "me" | "ro" | "tr") => "latn",
        ("sd", "in") => "deva",
        ("zh", "au" | "bn" | "gb" | "gf" | "hk" | "id" | "mo" | "pa" | "pf" | "ph" | "sr" | "th" | "tw" | "us" | "vn") => "hant",
        ("yue", "cn") => "hans",
        _ => usual_script(&language),
    };
    (published, script.to_owned())
}

/// The script subtag a language is usually written in; Latin for a language not in the table.
fn usual_script(language: &str) -> &'static str {
    match language {
        "ja" => "jpan",
        "ko" => "kore",
        "zh" | "wuu" => "hans",
        "yue" => "hant",
        "be" | "bg" | "ba" | "ce" | "cv" | "kk" | "ky" | "mk" | "mn" | "ru" | "sah" | "sr" | "tg" | "tt" | "uk" => "cyrl",
        "el" => "grek",
        "ar" | "ckb" | "fa" | "ks" | "ps" | "sd" | "ug" | "ur" => "arab",
        "he" | "yi" => "hebr",
        "syr" => "syrc",
        "dv" => "thaa",
        "ka" => "geor",
        "hy" => "armn",
        "hi" | "mr" | "ne" | "sa" | "kok" | "mai" | "bho" => "deva",
        "bn" | "as" | "mni" => "beng",
        "pa" => "guru",
        "gu" => "gujr",
        "or" => "orya",
        "ta" => "taml",
        "te" => "telu",
        "kn" => "knda",
        "ml" => "mlym",
        "si" => "sinh",
        "th" => "thai",
        "lo" => "laoo",
        "km" => "khmr",
        "my" => "mymr",
        "am" | "ti" => "ethi",
        "bo" | "dz" => "tibt",
        // Scripts `craft_i18n::Script` has no name for: `iu-Latn-CA` is another script than `iu`.
        "iu" => "cans",
        "ii" => "yiii",
        "chr" => "cher",
        _ => "latn",
    }
}

/// The names of `family` in other languages: the typographic records, then the legacy ones of the languages those leave
/// out (`宋体` beside an English-only typographic `SimSun`). Without a typographic family, the legacy records. Each name
/// once in a language; the family's own name only where it is a name in a language other than English.
pub(crate) fn localized_families(
    family: &str,
    typographic: Option<&[(Option<String>, String)]>,
    legacy: &[(Option<String>, String)],
) -> Vec<LocalizedName> {
    let written = |language: &Option<String>| language.as_deref().map(written_language);
    let english = |language: &Option<String>| written(language).is_some_and(|(l, _)| l == "en");
    let (records, legacy_only) = typographic.map_or((legacy, &[][..]), |records| (records, legacy));
    let named: HashSet<_> = records.iter().map(|(language, _)| written(language)).collect();
    // Beside an English typographic family, the English legacy names are those of one weight (`Roboto Light`). Another
    // language that repeats one has no name of its own for the family, so it has the family's.
    let names_family = records.iter().any(|(language, _)| english(language));
    let weight_names: HashSet<&str> = legacy_only.iter().filter(|(l, _)| names_family && english(l)).map(|(_, n)| n.as_str()).collect();
    let legacy_only = legacy_only
        .iter()
        .filter(|(language, _)| !named.contains(&written(language)))
        .map(|(language, n)| (language, if weight_names.contains(n.as_str()) { family } else { n.as_str() }));
    let mut names: Vec<LocalizedName> = Vec::new();
    for (language, name) in records.iter().map(|(language, n)| (language, n.as_str())).chain(legacy_only) {
        if name == family && (language.is_none() || english(language)) {
            continue;
        }
        let name = LocalizedName { language: language.clone(), name: name.to_owned() };
        if !names.contains(&name) {
            names.push(name);
        }
    }
    names
}

/// The faces `font` (face `index` of its file) offers: the face itself, then the named instances
/// of a variable font. Empty when it has no family name.
pub(crate) fn font_faces(font: &skrifa::FontRef<'_>, outlines: Outlines, index: u32, path: Option<&Path>, source: Source) -> Vec<Face> {
    let Some(family) = name(font, &[StringId::TYPOGRAPHIC_FAMILY_NAME, StringId::FAMILY_NAME]) else { return vec![] };
    let style = name(font, &[StringId::TYPOGRAPHIC_SUBFAMILY_NAME, StringId::SUBFAMILY_NAME]).unwrap_or_else(|| "Regular".into());
    let typo_family = localized(font, StringId::TYPOGRAPHIC_FAMILY_NAME);
    let typo_style = all_names(font, StringId::TYPOGRAPHIC_SUBFAMILY_NAME);
    let legacy_family = localized(font, StringId::FAMILY_NAME);
    let legacy_style = localized(font, StringId::SUBFAMILY_NAME);

    // `name` read past the record cap `localized` keeps, so it decides whether a typographic family exists.
    let has_typo_family = name(font, &[StringId::TYPOGRAPHIC_FAMILY_NAME]).is_some();
    let family_records = if has_typo_family { &typo_family } else { &legacy_family };
    let localized_families = localized_families(&family, has_typo_family.then_some(typo_family.as_slice()), &legacy_family);
    let mut families: Vec<String> = std::iter::once(family.as_str()).chain(family_records.iter().map(|(_, f)| f.as_str())).map(norm).collect();
    // A legacy style names the face beside its legacy family only when the font has a
    // typographic style: every weight of `Hiragino Sans` is `Regular` in its own legacy family.
    let style_names: Vec<String> = if typo_style.is_empty() { legacy_style.iter().map(|(_, s)| s.clone()).collect() } else { typo_style };
    let mut styles: Vec<String> = std::iter::once(style.as_str()).chain(style_names.iter().map(String::as_str)).map(norm).collect();
    // Sorted and distinct; the budget counts distinct pairs, so repeats across languages do not
    // crowd out real ones.
    let mut legacy_pairs: std::collections::BTreeSet<(String, String)> = std::collections::BTreeSet::new();
    if has_typo_family {
        let pairs = legacy_family
            .iter()
            .flat_map(|(lf, f)| legacy_style.iter().filter(move |(ls, _)| ls == lf).map(move |(_, s)| (norm(f), norm(s))))
            .filter(|(f, s)| !f.is_empty() && !s.is_empty());
        for pair in pairs {
            legacy_pairs.insert(pair);
            if legacy_pairs.len() == MAX_LEGACY_PAIRS {
                break;
            }
        }
    }
    let legacy: Vec<(String, String)> = legacy_pairs.into_iter().collect();
    let mut postscript: Vec<String> = all_names(font, StringId::POSTSCRIPT_NAME).iter().map(|n| norm(n)).collect();
    let mut full_names: Vec<String> = all_names(font, StringId::FULL_NAME).iter().map(|n| norm(n)).collect();
    // `all_names` is capped; the names `FaceInfo` reports stay findable even when the cap cut them.
    postscript.extend(name(font, &[StringId::POSTSCRIPT_NAME]).map(|n| norm(&n)));
    full_names.extend(name(font, &[StringId::FULL_NAME]).map(|n| norm(&n)));
    for v in [&mut families, &mut styles, &mut full_names, &mut postscript] {
        sort_dedup(v);
    }

    let os2 = font.os2().ok();
    let weight = os2
        .as_ref()
        .map(|t| t.us_weight_class())
        .map(|w| if (1..10).contains(&w) { w * 100 } else { w })
        .filter(|w| (1..=1000).contains(w))
        .map_or_else(|| style_weight(&style), f32::from);
    let width = os2.as_ref().and_then(|t| width_class_percent(t.us_width_class())).unwrap_or_else(|| style_width(&style));
    let selection_italic = os2.as_ref().is_some_and(|t| {
        let f = t.fs_selection();
        f.contains(skrifa::raw::tables::os2::SelectionFlags::ITALIC) || f.contains(skrifa::raw::tables::os2::SelectionFlags::OBLIQUE)
    });
    let fs_type = os2.as_ref().map_or(0, |t| t.fs_type());
    let code_pages = os2.as_ref().map_or([0, 0], |t| [t.ul_code_page_range_1().unwrap_or(0), t.ul_code_page_range_2().unwrap_or(0)]);
    let weight_class = os2.as_ref().map(|t| t.us_weight_class());
    let family_class = os2.as_ref().map_or(0, |t| t.s_family_class());
    let mut panose = [0u8; 10];
    if let Some(digits) = os2.as_ref().map(|t| t.panose_10()) {
        for (slot, digit) in panose.iter_mut().zip(digits.iter()) {
            *slot = *digit;
        }
    }
    let fixed_pitch = font.post().ok().is_some_and(|p| p.is_fixed_pitch() != 0);
    let axes = font.axes();
    let legacy_pair = has_typo_family
        .then(|| name(font, &[StringId::FAMILY_NAME]))
        .flatten()
        .filter(|f| *f != family)
        .map(|f| (f, name(font, &[StringId::SUBFAMILY_NAME])));

    let info = FaceInfo {
        family: family.clone(),
        style: style.clone(),
        legacy_family: legacy_pair.as_ref().map(|(f, _)| f.clone()),
        legacy_style: legacy_pair.and_then(|(_, s)| s),
        localized_families,
        full_name: name(font, &[StringId::FULL_NAME]),
        postscript_name: name(font, &[StringId::POSTSCRIPT_NAME]),
        weight,
        width,
        italic: selection_italic || style_italic(&style),
        variations: vec![],
        variable: !axes.is_empty(),
        outlines,
        fs_type,
        code_pages,
        weight_class,
        family_class,
        panose,
        fixed_pitch,
        path: path.map(Path::to_path_buf),
        file_bytes: None,
        index,
        source,
        blob: None,
        indexed_stamp: IndexedStamp::default(),
        hidden: false,
        found_in: FoundIn::default(),
    };
    let mut keys = Keys { families, styles, legacy, full_names, postscript };
    let instances = named_instances(font, &info, &mut keys);
    std::iter::once(Face { info, keys, unlisted: false, partly_read: None }).chain(instances).collect()
}

/// The named instances of a variable face (its `fvar` table) as faces of its family, without the
/// default instance (the face itself) and without names already taken. The default instance's
/// name, when it isn't the face's style (a face `Regular` whose default instance is `Book`), names
/// the face too. Damaged tables give fewer instances or none.
fn named_instances(font: &skrifa::FontRef<'_>, face: &FaceInfo, keys: &mut Keys) -> Vec<Face> {
    let axes = font.axes();
    if axes.is_empty() || axes.len() > MAX_AXES {
        return vec![];
    }
    let tags: Vec<[u8; 4]> = axes.iter().map(|a| a.tag().to_be_bytes()).collect();
    let defaults: Vec<f32> = axes.iter().map(|a| a.default_value()).collect();
    // Instances without a PostScript name of their own are named `<prefix>-<style>` (Adobe
    // Technical Note #5902).
    let prefix = name(font, &[StringId::VARIATIONS_POSTSCRIPT_NAME_PREFIX]).unwrap_or_else(|| face.family.replace(' ', ""));
    let mut taken = vec![norm(&face.style)];
    let mut out = Vec::new();
    // Instances may share name IDs, so each ID is looked up once for the face.
    let mut named = std::collections::HashMap::new();
    let mut instance_name = |id: StringId| named.entry(id.to_u16()).or_insert_with(|| name(font, &[id])).clone();
    for inst in font.named_instances().iter().take(MAX_INSTANCES) {
        let coords: Vec<f32> = inst.user_coords().take(MAX_AXES).collect();
        if coords.len() != tags.len() || coords.iter().any(|c| !c.is_finite()) {
            continue;
        }
        let Some(style) = instance_name(inst.subfamily_name_id()) else { continue };
        let ns = norm(&style);
        if ns.is_empty() || taken.contains(&ns) {
            continue;
        }
        let ps_default = format!("{prefix}-{}", style.replace(' ', ""));
        taken.push(ns.clone());
        if coords.iter().zip(&defaults).all(|(c, d)| (c - d).abs() < 1e-3) {
            keys.styles.push(ns);
            keys.postscript.push(norm(&ps_default));
            continue;
        }
        let axis = |tag: &[u8; 4]| tags.iter().zip(&coords).find(|(t, _)| *t == tag).map(|(_, v)| *v);
        let weight = axis(b"wght").map_or_else(|| style_weight(&style), |w| w.clamp(1.0, 1000.0));
        let width = axis(b"wdth").map_or_else(|| style_width(&style), |w| w.clamp(25.0, 400.0));
        let italic = style_italic(&style) || axis(b"ital").is_some_and(|v| v >= 0.5) || axis(b"slnt").is_some_and(|v| v != 0.0);
        let own_ps = inst.postscript_name_id().and_then(&mut instance_name);
        let mut styles: Vec<String> = std::iter::once(style.clone()).chain(all_names(font, inst.subfamily_name_id())).map(|s| norm(&s)).collect();
        let mut postscript: Vec<String> =
            inst.postscript_name_id().map(|id| all_names(font, id)).unwrap_or_default().iter().map(|n| norm(n)).collect();
        postscript.push(norm(&ps_default));
        postscript.extend(own_ps.as_deref().map(norm));
        sort_dedup(&mut styles);
        sort_dedup(&mut postscript);
        let info = FaceInfo {
            style,
            legacy_family: None,
            legacy_style: None,
            full_name: None,
            postscript_name: Some(own_ps.unwrap_or(ps_default)),
            weight,
            width,
            italic,
            variations: tags.iter().copied().zip(coords.iter().copied()).collect(),
            ..face.clone()
        };
        let keys = Keys { families: keys.families.clone(), styles, legacy: vec![], full_names: vec![], postscript };
        out.push(Face { info, keys, unlisted: false, partly_read: None });
    }
    sort_dedup(&mut keys.styles);
    sort_dedup(&mut keys.postscript);
    out
}

/// How many faces `data` (a font file or collection) holds; 0 when it isn't one.
pub(crate) fn face_count(data: &[u8]) -> u32 {
    match FileRef::new(data) {
        Ok(FileRef::Font(_)) => 1,
        Ok(FileRef::Collection(c)) => c.len(),
        Err(_) => 0,
    }
}

/// The faces of every font in `data`, at most `max_faces` font faces read.
pub(crate) fn data_faces(data: &[u8], max_faces: u32, path: Option<&Path>, source: Source) -> Vec<Face> {
    data_faces_with_color_bitmaps(data, max_faces, path, source, false)
}

/// Read byte-backed faces for an app that explicitly supports color bitmap glyphs.
pub(crate) fn data_faces_with_color_bitmaps(data: &[u8], max_faces: u32, path: Option<&Path>, source: Source, color_bitmaps: bool) -> Vec<Face> {
    use skrifa::bitmap::{BitmapFormat, BitmapStrikes};

    (0..face_count(data).min(max_faces))
        .filter_map(|i| Some((i, skrifa::FontRef::from_index(data, i).ok()?)))
        .filter_map(|(i, f)| {
            let kind = Outlines::of(|t| f.table_data(skrifa::Tag::new(t)).is_some()).or_else(|| {
                if !color_bitmaps {
                    return None;
                }
                [BitmapFormat::Sbix, BitmapFormat::Cbdt]
                    .into_iter()
                    .filter_map(|format| BitmapStrikes::with_format(&f, format))
                    .find(|strikes| !strikes.is_empty())
                    .map(|_| Outlines::ColorBitmap)
            })?;
            Some((i, kind, f))
        })
        .flat_map(|(i, outlines, f)| font_faces(&f, outlines, i, path, source))
        .collect()
}

/// The faces of the font file at `path`, reading only its table directories and `name`, `fvar`
/// and `OS/2` tables, at most `max_read` bytes in all: a scan opens thousands of files, many of
/// them megabytes long. A Mac suitcase font's `sfnt` resources are read instead. An error when the
/// file can't be opened or the system fails to read one of those parts, also when it read others.
pub(crate) fn file_faces(path: &Path, max_read: u64, source: Source) -> Result<Vec<Face>, FontFileError> {
    let read = confined_faces(path, max_read, source, None, false)?;
    match read.failed {
        Some(error) => Err(error.into()),
        None => Ok(read.faces),
    }
}

/// Every font file the tests' catalogs read, on any thread, in order. A test counts the ones in its own folder.
#[cfg(test)]
pub(crate) static FILES_READ: std::sync::Mutex<Vec<PathBuf>> = std::sync::Mutex::new(Vec::new());

/// The files the tests can't read whole, and the places where a read of them fails.
#[cfg(test)]
pub(crate) static FAILING_FILES: std::sync::Mutex<Vec<(PathBuf, std::ops::Range<u64>)>> = std::sync::Mutex::new(Vec::new());

/// A file that the system fails to read at the places `failing`.
#[cfg(test)]
struct FailingFile<'a> {
    file: &'a std::fs::File,
    failing: std::ops::Range<u64>,
}

#[cfg(test)]
impl<'a> FailingFile<'a> {
    /// `file`, opened at `path`, failing where [`FAILING_FILES`] says.
    fn of(file: &'a std::fs::File, path: &Path) -> Self {
        let failing = FAILING_FILES.lock().unwrap().iter().find(|(failing, _)| failing == path).map(|(_, places)| places.clone());
        Self { file, failing: failing.unwrap_or_default() }
    }
}

#[cfg(test)]
impl std::io::Read for FailingFile<'_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        use std::io::Seek as _;
        let at = self.file.stream_position()?;
        if self.failing.contains(&at) { Err(std::io::Error::other("bad sector")) } else { std::io::Read::read(&mut self.file, buf) }
    }
}

#[cfg(test)]
impl std::io::Seek for FailingFile<'_> {
    fn seek(&mut self, to: std::io::SeekFrom) -> std::io::Result<u64> {
        std::io::Seek::seek(&mut self.file, to)
    }
}

/// What [`confined_faces`] read of a file.
#[derive(Default)]
pub(crate) struct FileFaces {
    pub faces: Vec<Face>,
    /// Which file was opened and its state after it was read, where that was asked for and the system tells.
    pub opened: Option<Identity>,
    /// Why the system failed to read a part of the file, which can hold more faces then.
    pub failed: Option<std::io::Error>,
}

/// The faces of a file found under `confinement`, read as [`file_faces`] does, and with `identify` which file was opened
/// (`path` can lead to another one before and later). The faces read are also given when the system failed to read a part
/// of the file ([`FileFaces::failed`]). An error when the file can't be opened or is outside its folders.
pub(crate) fn confined_faces(
    path: &Path,
    max_read: u64,
    source: Source,
    confinement: Option<&Confinement>,
    identify: bool,
) -> Result<FileFaces, FontFileError> {
    #[cfg(test)]
    FILES_READ.lock().unwrap().push(path.to_path_buf());
    if crate::suitcase::check_suitcase(path)? {
        let size = crate::suitcase::fork_size(path)?;
        if size > max_read {
            return Ok(FileFaces::default());
        }
        let mut faces = Vec::new();
        let (fonts, opened) = crate::suitcase::scan_fonts(path, confinement)?;
        for (resource, font) in (0u32..).zip(fonts) {
            for mut face in data_faces(&font, 1, Some(path), source) {
                face.info.index = resource;
                face.info.file_bytes = Some(size);
                faces.push(face);
            }
        }
        let opened = opened.filter(|_| identify).map(|fork| Identity::of_suitcase(path, &fork));
        return Ok(FileFaces { faces, opened, failed: None });
    }
    let file = confined::open_font(path, confinement)?;
    let reader = &file;
    #[cfg(test)]
    let reader = FailingFile::of(reader, path);
    let (faces, failed) = reader_faces(reader, MAX_FACES, max_read, path, source);
    let opened = identify.then(|| file.metadata().ok()).flatten().map(|meta| Identity::of(path, &meta));
    Ok(FileFaces { faces, opened, failed })
}

/// Opens `path` for reading without blocking on a FIFO (`O_NONBLOCK`; it changes nothing for a regular file).
pub(crate) fn open_nonblocking(path: &Path) -> std::io::Result<std::fs::File> {
    let mut o = std::fs::OpenOptions::new();
    o.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.custom_flags(rustix::fs::OFlags::NONBLOCK.bits().cast_signed());
    }
    o.open(path)
}

/// The faces of the font file that `file` reads, and the first error of the system failing to read a part that is in the
/// file, which can hold more faces then. Reading past a damaged file's end is no such failure.
pub(crate) fn reader_faces(
    mut file: impl std::io::Read + std::io::Seek,
    max_faces: u32,
    max_read: u64,
    path: &Path,
    source: Source,
) -> (Vec<Face>, Option<std::io::Error>) {
    use std::io::SeekFrom;
    let mut read = 0u64;
    let (file_len, mut failed) = match file.seek(SeekFrom::End(0)) {
        Ok(len) => (len, None),
        Err(error) => (0, Some(error)),
    };
    let sized = failed.is_none();
    // How many reads failed, to tell which fonts of the file they were for.
    let failures = std::cell::Cell::new(0usize);
    let mut read_at = |offset: u64, len: usize| -> Option<Vec<u8>> {
        read = read.checked_add(u64::try_from(len).ok()?).filter(|r| *r <= max_read)?;
        let mut buf = vec![0; len];
        match file.seek(SeekFrom::Start(offset)).and_then(|_| file.read_exact(&mut buf)) {
            Ok(()) => Some(buf),
            Err(error) => {
                // A damaged file can point past its own end. A read that ended early inside the file as it was measured
                // failed, and so did one that points past that end once the file has lost some of its bytes.
                let past_end = error.kind() == std::io::ErrorKind::UnexpectedEof
                    && offset.saturating_add(len as u64) > file_len
                    && file.seek(SeekFrom::End(0)).is_ok_and(|now| now >= file_len);
                if !past_end {
                    failures.set(failures.get() + 1);
                    if failed.is_none() {
                        failed = Some(error);
                    }
                }
                None
            }
        }
    };
    let be32 = |b: &[u8], at: usize| b.get(at..at + 4).and_then(|s| s.try_into().ok()).map(u32::from_be_bytes);
    let Some(head) = read_at(0, 12) else { return (vec![], failed) };
    let starts: Vec<u32> = if head.starts_with(b"ttcf") {
        // A damaged count is capped by what the file can hold.
        let fits = u32::try_from(file_len.saturating_sub(12) / 4).unwrap_or(u32::MAX);
        let n = be32(&head, 8).unwrap_or(0).min(max_faces).min(fits) as usize;
        read_at(12, n * 4).map(|b| b.as_chunks::<4>().0.iter().map(|c| u32::from_be_bytes(*c)).collect()).unwrap_or_default()
    } else {
        vec![0]
    };
    let faces: Vec<Face> = (0u32..)
        .zip(starts)
        .filter_map(|(index, start)| {
            let dir = read_at(start.into(), 12)?;
            let tables = usize::from(u16::from_be_bytes(dir.get(4..6)?.try_into().ok()?));
            let records = read_at(u64::from(start) + 12, tables * 16)?;
            let records: Vec<&[u8]> = records.as_chunks::<16>().0.iter().map(|r| r.as_slice()).collect();
            let outlines = Outlines::of(|t| records.iter().any(|r| r.starts_with(t)))?;
            let mut table = |tag: &[u8; 4]| -> Option<Vec<u8>> {
                let rec = records.iter().find(|r| r.starts_with(tag))?;
                let (offset, len) = (be32(rec, 8)?, be32(rec, 12)?);
                if len > MAX_TABLE {
                    return None;
                }
                read_at(offset.into(), len as usize)
            };
            let name = table(b"name")?;
            let mut font = PartRead { outlines, tables: vec![(*b"name", name)], failed: vec![], file_len: sized.then_some(file_len) };
            for tag in [b"fvar", b"OS/2"] {
                let before = failures.get();
                match table(tag) {
                    Some(t) => font.tables.push((*tag, t)),
                    None if failures.get() > before => font.failed.push(*tag),
                    None => {}
                }
            }
            font.faces(index, Some(path), source)
        })
        .flatten()
        .collect();
    (faces, failed)
}

/// A font file holding `tables` (tag, data), sorted by tag as table directories are.
pub(crate) fn sfnt_of(tables: &[(&[u8; 4], &[u8])]) -> Option<Vec<u8>> {
    let mut tables = tables.to_vec();
    tables.sort_by_key(|t| *t.0);
    let n = u16::try_from(tables.len()).ok()?;
    let mut font = Vec::new();
    font.extend_from_slice(&0x0001_0000_u32.to_be_bytes());
    for v in [n, 0, 0, 0] {
        font.extend_from_slice(&v.to_be_bytes());
    }
    let mut offset = 12 + 16 * tables.len();
    for (tag, data) in &tables {
        font.extend_from_slice(*tag);
        for v in [0, u32::try_from(offset).ok()?, u32::try_from(data.len()).ok()?] {
            font.extend_from_slice(&v.to_be_bytes());
        }
        offset += data.len().next_multiple_of(4);
    }
    for (_, data) in &tables {
        font.extend_from_slice(data);
        font.resize(font.len().next_multiple_of(4), 0);
    }
    Some(font)
}

/// Whether `path` has a font file's extension (`.ttf`, `.otf`, `.ttc`, `.otc`, in any case), as
/// the scan picks files in a folder.
pub fn is_font_file(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| ["ttf", "otf", "ttc", "otc"].iter().any(|x| e.eq_ignore_ascii_case(x)))
}

#[cfg(test)]
mod tests {
    use super::decode_legacy;

    /// The per-code decoding as it was before the decoder was shared.
    fn reference(bytes: &[u8], encoding: &'static encoding_rs::Encoding) -> String {
        let decode = |bytes: &[u8]| encoding.decode_without_bom_handling_and_without_replacement(bytes).map(|text| text.into_owned());
        if !bytes.contains(&0) {
            return decode(bytes).unwrap_or_default();
        }
        let (codes, rest) = bytes.as_chunks::<2>();
        if !rest.is_empty() {
            return String::new();
        }
        let end = codes.iter().rposition(|code| *code != [0, 0]).map_or(0, |i| i + 1);
        let mut text = String::new();
        for &[high, low] in &codes[..end] {
            if low == 0 {
                return String::new();
            }
            let code = [high, low];
            let Some(decoded) = decode(if high == 0 { &code[1..] } else { &code[..] }) else { return String::new() };
            text.push_str(&decoded);
        }
        text
    }

    #[test]
    fn windows_legacy_codes_decode_as_one_code_at_a_time() {
        let cases: &[(&[u8], &'static encoding_rs::Encoding)] = &[
            (&[0, b'A', 0, b'b', 0, b'1'], encoding_rs::GBK),
            (&[0xB0, 0xA1, 0, b'A', 0xD6, 0xD0], encoding_rs::GBK),
            (&[0, 0x81, 0, 0x40], encoding_rs::GBK),
            (&[0, 0x81], encoding_rs::GBK),
            (&[0xB0, 0xA1, 0xD6, 0], encoding_rs::GBK),
            (&[0, b'A', 0, 0, 0, 0], encoding_rs::GBK),
            (&[0x81, 0x40, 0xB0, 0xA1], encoding_rs::SHIFT_JIS),
            (&[0, 0xB1, 0, 0xB2], encoding_rs::SHIFT_JIS),
            (&[0xA4, 0x40, 0, b'x'], encoding_rs::BIG5),
            (&[0xB0, 0xA1, 0, b'z'], encoding_rs::EUC_KR),
            (&[0, b'A', 0xB0], encoding_rs::GBK),
        ];
        for (bytes, encoding) in cases {
            assert_eq!(decode_legacy(bytes, 3, encoding), reference(bytes, encoding), "{bytes:02X?}");
        }
        assert_eq!(decode_legacy(&[0xB0, 0xA1, 0, b'A'], 3, encoding_rs::GBK), "\u{554A}A");
        assert_eq!(decode_legacy(&[0, 0x81, 0, 0x40], 3, encoding_rs::GBK), "");
    }
}
