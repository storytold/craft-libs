//! Reading face records from font files: the table directory and the `name`, `OS/2` and `fvar`
//! tables, never the whole file.

use std::path::{Path, PathBuf};

use skrifa::MetadataProvider;
use skrifa::raw::tables::name::{Name, NameRecord};
use skrifa::raw::{FileRef, TableProvider};
use skrifa::string::{LocalizedString, StringId};

use crate::catalog::ScopeId;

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

/// The kind of outlines a face draws: the first of its outline tables found.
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
}

impl Outlines {
    /// The outlines of a face that has the tables `has` reports, in the order of the outline
    /// tables: `glyf`, `CFF `, `CFF2`, `VARC`. `None` when it has none: a face with none (outlines
    /// in Apple's `hvgl` table, bitmaps only) draws nothing and is left out.
    pub(crate) fn of(has: impl Fn(&[u8; 4]) -> bool) -> Option<Self> {
        [(b"glyf", Self::TrueType), (b"CFF ", Self::Cff), (b"CFF2", Self::Cff2), (b"VARC", Self::Composite)]
            .into_iter()
            .find_map(|(tag, kind)| has(tag).then_some(kind))
    }
}

/// Whether a face that has the tables `has` reports draws colour glyphs: it has a `COLR`, `SVG `,
/// `CBDT` or `sbix` table.
pub(crate) fn has_color_tables(has: impl Fn(&[u8; 4]) -> bool) -> bool {
    [b"COLR", b"SVG ", b"CBDT", b"sbix"].into_iter().any(has)
}

/// The suffix that tells a face's technology apart from a same-named family's other faces: `"TT"`
/// for TrueType outlines, `"OTF"` for `CFF `, `CFF2` and `VARC` outlines (`"<family> (TT)"`).
pub fn format_suffix(face: &FaceInfo) -> &'static str {
    match face.outlines {
        Outlines::TrueType => "TT",
        Outlines::Cff | Outlines::Cff2 | Outlines::Composite => "OTF",
    }
}

/// The family and the format suffix of a name that ends in one in parentheses
/// (`"Minion Pro (OTF)"` gives `("Minion Pro", "OTF")`). The suffix is TT, TTF, TTC, OTF or T1 in
/// any case, and comes back in upper case. `None` when the name has no such suffix or nothing
/// before it.
pub fn split_format_suffix(name: &str) -> Option<(&str, &str)> {
    let rest = name.trim_end().strip_suffix(')')?;
    let open = rest.rfind('(')?;
    let inner = rest.get(open + 1..)?.trim();
    let suffix = ["TT", "TTF", "TTC", "OTF", "T1"].into_iter().find(|s| s.eq_ignore_ascii_case(inner))?;
    let base = rest.get(..open)?.trim_end();
    (!base.is_empty()).then_some((base, suffix))
}

/// Whether `face` is of the technology a suffix from [`split_format_suffix`] names: TrueType for
/// TT, TTF and TTC, the others for OTF, any for T1.
pub fn has_technology(face: &FaceInfo, suffix: &str) -> bool {
    match suffix {
        "T1" => true,
        "OTF" => format_suffix(face) == "OTF",
        _ => format_suffix(face) == "TT",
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
    /// The family's names in other languages (`ヒラギノ角ゴシック`).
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
    /// The kind of outlines the face draws.
    pub outlines: Outlines,
    /// The face has colour glyphs: a `COLR`, `SVG `, `CBDT` or `sbix` table.
    pub color: bool,
    /// The WWS family (name ID 21) when it differs from [`FaceInfo::family`] (`Test Sans
    /// Condensed` in the family `Test Sans`); `None` for a named instance.
    pub wws_family: Option<String>,
    /// The WWS style (name ID 22) when it differs from [`FaceInfo::style`] (`Bold` beside the style
    /// `Bold Condensed`); `None` for a named instance.
    pub wws_style: Option<String>,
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
    /// The scope it was added to ([`FaceInfo::scope`]).
    pub(crate) scope: Option<ScopeId>,
}

impl FaceInfo {
    /// Whether the platform leaves the face out of its list of available fonts: a face the scan found in a
    /// font folder that no complete lister named ([`crate::Catalog::with_complete_lister`]). Font lists leave
    /// it out ([`crate::Catalog::listed_families`]), while lookups by name still find it.
    pub fn is_hidden(&self) -> bool {
        self.hidden
    }

    /// The scope the face was added to ([`crate::Catalog::add_scoped_bytes`]); `None` for a face every lookup sees.
    pub fn scope(&self) -> Option<ScopeId> {
        self.scope
    }

    /// A number that changes when the face's file is saved again (its size or modification time), as the catalog
    /// last read the file; `None` for a face added as bytes or one whose file the catalog has no record of.
    pub fn file_revision(&self) -> Option<u64> {
        self.indexed_stamp.observed()
    }

    /// A number that tells apart the bytes faces were added from ([`crate::Catalog::add_bytes`],
    /// [`crate::Catalog::add_scoped_bytes`]): the same for the faces of one addition, and never given to another
    /// addition by the same catalog; `None` for a face of a file.
    pub fn bytes_revision(&self) -> Option<u64> {
        self.blob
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
}

/// Every name a face answers to besides its family and style, normalized ([`norm`]).
#[derive(Clone, Debug, Default)]
pub(crate) struct Keys {
    /// Its family in every language, typographic else legacy.
    pub families: Vec<String>,
    /// Its style in every language, and a variable font's default instance's name.
    pub styles: Vec<String>,
    /// Legacy family and style pairs (`Hiragino Sans W3` / `Regular`), per language record.
    pub legacy: Vec<(String, String)>,
    pub full_names: Vec<String>,
    pub postscript: Vec<String>,
    /// The WWS family and style, when the font has a WWS family of its own ([`FaceInfo::wws_family`]); the style is
    /// the face's style when the font names no WWS style.
    pub wws: Option<(String, String)>,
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
/// and its decoded text.
fn name_records<'a>(font: &skrifa::FontRef<'a>, id: StringId) -> impl Iterator<Item = (Option<String>, String)> {
    name_entries(font, id).map(|(language, record)| (language, record.text()))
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
        let Some(decoded) = decode(if high == 0 { &code[1..] } else { &code[..] }) else { return String::new() };
        text.push_str(&decoded);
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

/// The faces `font` (face `index` of its file) offers: the face itself, then the named instances
/// of a variable font. Empty when it has no family name.
pub(crate) fn font_faces(font: &skrifa::FontRef<'_>, outlines: Outlines, color: bool, index: u32, path: Option<&Path>, source: Source) -> Vec<Face> {
    let Some(family) = name(font, &[StringId::TYPOGRAPHIC_FAMILY_NAME, StringId::FAMILY_NAME]) else { return vec![] };
    let style = name(font, &[StringId::TYPOGRAPHIC_SUBFAMILY_NAME, StringId::SUBFAMILY_NAME]).unwrap_or_else(|| "Regular".into());
    let typo_family = localized(font, StringId::TYPOGRAPHIC_FAMILY_NAME);
    let typo_style = all_names(font, StringId::TYPOGRAPHIC_SUBFAMILY_NAME);
    let legacy_family = localized(font, StringId::FAMILY_NAME);
    let legacy_style = localized(font, StringId::SUBFAMILY_NAME);

    // `name` read past the record cap `localized` keeps, so it decides whether a typographic family exists.
    let has_typo_family = name(font, &[StringId::TYPOGRAPHIC_FAMILY_NAME]).is_some();
    let family_records = if has_typo_family { &typo_family } else { &legacy_family };
    // A language the typographic records leave out keeps its legacy name (`宋体` beside an English-only typographic `SimSun`).
    let legacy_only = legacy_family.iter().filter(|(language, _)| has_typo_family && !typo_family.iter().any(|(l, _)| l == language));
    let mut localized_families: Vec<LocalizedName> = Vec::new();
    for (language, n) in family_records.iter().chain(legacy_only) {
        if *n != family && !localized_families.iter().any(|l| l.name == *n) {
            localized_families.push(LocalizedName { language: language.clone(), name: n.clone() });
        }
    }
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
    let (wws_family, wws_style) = wws_names(font, &family, &style);
    let wws = wws_family.as_deref().map(|f| (norm(f), norm(wws_style.as_deref().unwrap_or(&style)))).filter(|(f, _)| !f.is_empty());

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
        color,
        wws_family,
        wws_style,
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
        scope: None,
    };
    let mut keys = Keys { families, styles, legacy, full_names, postscript, wws };
    let instances = named_instances(font, &info, &mut keys);
    std::iter::once(Face { info, keys }).chain(instances).collect()
}

/// The face's WWS family and style as [`FaceInfo`] reports them: each when it differs from the
/// typographic name.
fn wws_names(font: &skrifa::FontRef<'_>, family: &str, style: &str) -> (Option<String>, Option<String>) {
    let wws_family = name(font, &[StringId::WWS_FAMILY_NAME]).filter(|f| f != family);
    let wws_style = name(font, &[StringId::WWS_SUBFAMILY_NAME]).filter(|s| s != style);
    (wws_family, wws_style)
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
            wws_family: None,
            wws_style: None,
            ..face.clone()
        };
        let keys = Keys { families: keys.families.clone(), styles, legacy: vec![], full_names: vec![], postscript, wws: None };
        out.push(Face { info, keys });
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
    (0..face_count(data).min(max_faces))
        .filter_map(|i| Some((i, skrifa::FontRef::from_index(data, i).ok()?)))
        .filter_map(|(i, f)| Some((i, Outlines::of(|t| f.table_data(skrifa::Tag::new(t)).is_some())?, f)))
        .flat_map(|(i, outlines, f)| {
            let color = has_color_tables(|t| f.table_data(skrifa::Tag::new(t)).is_some());
            font_faces(&f, outlines, color, i, path, source)
        })
        .collect()
}

/// The faces of the font file at `path`, reading only its table directories and `name`, `fvar`
/// and `OS/2` tables, at most `max_read` bytes in all: a scan opens thousands of files, many of
/// them megabytes long. A Mac suitcase font's `sfnt` resources are read instead.
pub(crate) fn file_faces(path: &Path, max_read: u64, source: Source) -> Vec<Face> {
    if crate::suitcase::is_suitcase(path) {
        if crate::suitcase::fork_len(path) > max_read {
            return vec![];
        }
        let mut faces = Vec::new();
        let file_bytes = Some(crate::suitcase::fork_len(path));
        for (resource, font) in (0u32..).zip(crate::suitcase::read_fonts(path)) {
            for mut face in data_faces(&font, 1, Some(path), source) {
                face.info.index = resource;
                face.info.file_bytes = file_bytes;
                faces.push(face);
            }
        }
        return faces;
    }
    // A path that names something other than a regular file now (a FIFO swapped in after the caller's check) is read
    // as no font.
    match open_nonblocking(path) {
        Ok(file) if file.metadata().is_ok_and(|m| m.is_file()) => reader_faces(file, MAX_FACES, max_read, path, source),
        _ => vec![],
    }
}

/// Opens `path` for reading without blocking on a FIFO (`O_NONBLOCK`; it changes nothing for a regular file).
/// `O_NONBLOCK` has no std constant (no libc dependency here): it is 0o4000 on most Linux targets, 0x80 on Linux MIPS
/// and on Haiku, 0x4000 on Linux SPARC and 4 on the BSD family, and the open stays a plain one on any other target.
pub(crate) fn open_nonblocking(path: &Path) -> std::io::Result<std::fs::File> {
    let mut o = std::fs::OpenOptions::new();
    o.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        #[cfg(all(
            any(target_os = "linux", target_os = "android"),
            any(target_arch = "mips", target_arch = "mips32r6", target_arch = "mips64", target_arch = "mips64r6")
        ))]
        o.custom_flags(0x80);
        #[cfg(target_os = "haiku")]
        o.custom_flags(0x80);
        #[cfg(all(any(target_os = "linux", target_os = "android"), any(target_arch = "sparc", target_arch = "sparc64")))]
        o.custom_flags(0x4000);
        #[cfg(all(
            any(target_os = "linux", target_os = "android"),
            not(any(
                target_arch = "mips",
                target_arch = "mips32r6",
                target_arch = "mips64",
                target_arch = "mips64r6",
                target_arch = "sparc",
                target_arch = "sparc64"
            ))
        ))]
        o.custom_flags(0o4000);
        #[cfg(any(
            target_os = "macos",
            target_os = "ios",
            target_os = "freebsd",
            target_os = "netbsd",
            target_os = "openbsd",
            target_os = "dragonfly"
        ))]
        o.custom_flags(0x4);
    }
    o.open(path)
}

fn reader_faces(mut file: impl std::io::Read + std::io::Seek, max_faces: u32, max_read: u64, path: &Path, source: Source) -> Vec<Face> {
    use std::io::SeekFrom;
    let mut read = 0u64;
    let file_len = file.seek(SeekFrom::End(0)).unwrap_or(0);
    let mut read_at = |offset: u64, len: usize| -> Option<Vec<u8>> {
        read = read.checked_add(u64::try_from(len).ok()?).filter(|r| *r <= max_read)?;
        let mut buf = vec![0; len];
        file.seek(SeekFrom::Start(offset)).ok()?;
        file.read_exact(&mut buf).ok()?;
        Some(buf)
    };
    let be32 = |b: &[u8], at: usize| b.get(at..at + 4).and_then(|s| s.try_into().ok()).map(u32::from_be_bytes);
    let Some(head) = read_at(0, 12) else { return vec![] };
    let starts: Vec<u32> = if head.starts_with(b"ttcf") {
        // A damaged count is capped by what the file can hold.
        let fits = u32::try_from(file_len.saturating_sub(12) / 4).unwrap_or(u32::MAX);
        let n = be32(&head, 8).unwrap_or(0).min(max_faces).min(fits) as usize;
        read_at(12, n * 4).map(|b| b.as_chunks::<4>().0.iter().map(|c| u32::from_be_bytes(*c)).collect()).unwrap_or_default()
    } else {
        vec![0]
    };
    (0u32..)
        .zip(starts)
        .filter_map(|(index, start)| {
            let dir = read_at(start.into(), 12)?;
            let tables = usize::from(u16::from_be_bytes(dir.get(4..6)?.try_into().ok()?));
            let records = read_at(u64::from(start) + 12, tables * 16)?;
            let records: Vec<&[u8]> = records.as_chunks::<16>().0.iter().map(|r| r.as_slice()).collect();
            let outlines = Outlines::of(|t| records.iter().any(|r| r.starts_with(t)))?;
            // As `FontRef::table_data` reads a table: the first record of the tag, at a non-zero offset, inside the file.
            let color = has_color_tables(|t| {
                records
                    .iter()
                    .find(|r| r.starts_with(t))
                    .and_then(|r| Some((be32(r, 8)?, be32(r, 12)?)))
                    .is_some_and(|(offset, len)| offset != 0 && u64::from(offset) + u64::from(len) <= file_len)
            });
            let mut table = |tag: &[u8; 4]| -> Option<Vec<u8>> {
                let rec = records.iter().find(|r| r.starts_with(tag))?;
                let (offset, len) = (be32(rec, 8)?, be32(rec, 12)?);
                if len > MAX_TABLE {
                    return None;
                }
                read_at(offset.into(), len as usize)
            };
            let name = table(b"name")?;
            let mut tables: Vec<(&[u8; 4], Vec<u8>)> = vec![(b"name", name)];
            for tag in [b"fvar", b"OS/2"] {
                if let Some(t) = table(tag) {
                    tables.push((tag, t));
                }
            }
            let refs: Vec<(&[u8; 4], &[u8])> = tables.iter().map(|(t, d)| (*t, d.as_slice())).collect();
            let font = sfnt_of(&refs)?;
            Some(font_faces(&skrifa::FontRef::new(&font).ok()?, outlines, color, index, Some(path), source))
        })
        .flatten()
        .map(|mut face| {
            face.info.file_bytes = Some(file_len);
            face
        })
        .collect()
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
