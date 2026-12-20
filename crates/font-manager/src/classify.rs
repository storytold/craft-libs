//! A family's class and the scripts its regular face covers, read from the faces' tables without the UI. The picker's
//! class and script filters use these, and so can an app that filters families headless with the same class set.

use craft_font_catalog::{Catalog, CatalogView, FaceData, FaceInfo, FontFileError};
use skrifa::MetadataProvider as _;
use skrifa::raw::{FontRef, TableProvider};

/// Photoshop's font classes, in its filter menu order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "ui", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "ui", serde(rename_all = "snake_case"))]
#[non_exhaustive]
pub enum FontClass {
    /// Serif faces.
    Serif,
    /// Slab serif faces.
    SlabSerif,
    /// Sans serif faces.
    SansSerif,
    /// Script faces.
    Script,
    /// Monospaced faces.
    Monospace,
    /// Handwritten faces.
    Handwritten,
    /// Blackletter faces.
    Blackletter,
    /// Decorative faces.
    Decorative,
}

impl FontClass {
    /// Every class, in menu order.
    pub const ALL: [FontClass; 8] = [
        FontClass::Serif,
        FontClass::SlabSerif,
        FontClass::SansSerif,
        FontClass::Script,
        FontClass::Monospace,
        FontClass::Handwritten,
        FontClass::Blackletter,
        FontClass::Decorative,
    ];

    /// The class of a family from its PANOSE and OS/2 data, else from its name; `None` when the
    /// face can't be read.
    pub fn of(catalog: &Catalog, family: &str) -> Option<FontClass> {
        class_of(catalog, family)
    }

    /// [`FontClass::of`] in a document's view of the catalog ([`Catalog::view`]).
    pub fn of_in(view: &CatalogView, family: &str) -> Option<FontClass> {
        class_of_in(view, family)
    }
}

/// Coverage from the face: Latin, the basic Latin letters in the cmap; East Asian, the CJK Windows code pages
/// (JIS, Simplified/Traditional Chinese, Wansung, Johab) or CJK ideographs/kana/Hangul when no code pages are declared;
/// Japanese, the OS/2 kana or CJK unicode-range bits or the JIS code page bit, or a Japanese family name; Thai, U+0E01
/// and U+0E32 in the cmap; an Indic script, its letter KA and vowel sign AA in the cmap. Read lazily like the class.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum FontScript {
    /// The basic Latin letters.
    Latin,
    /// Chinese, Japanese or Korean fonts.
    EastAsian,
    /// Japanese kana and CJK.
    Japanese,
    /// Thai.
    Thai,
    /// Devanagari.
    Devanagari,
    /// Bengali.
    Bengali,
    /// Gurmukhi.
    Gurmukhi,
    /// Gujarati.
    Gujarati,
    /// Odia.
    Odia,
    /// Tamil.
    Tamil,
    /// Telugu.
    Telugu,
    /// Kannada.
    Kannada,
    /// Malayalam.
    Malayalam,
}

impl FontScript {
    /// Every script the script row can offer, in order.
    pub const ALL: [FontScript; 13] = [
        FontScript::Latin,
        FontScript::EastAsian,
        FontScript::Japanese,
        FontScript::Thai,
        FontScript::Devanagari,
        FontScript::Bengali,
        FontScript::Gurmukhi,
        FontScript::Gujarati,
        FontScript::Odia,
        FontScript::Tamil,
        FontScript::Telugu,
        FontScript::Kannada,
        FontScript::Malayalam,
    ];

    /// The script other than Latin that the picker reads and `language` (a code such as `ja`, `zh-Hant` or `pa-Arab`)
    /// is written in: its script subtag when it has one, else its language's usual script. `None` for a language
    /// written in Latin or in a script the picker does not read.
    pub fn of_language(language: &str) -> Option<FontScript> {
        // A single-character subtag starts an extension or private use, whose subtags name no script.
        let mut subtags = language.split(['-', '_']).take_while(|tag| tag.len() != 1);
        let primary = subtags.next().unwrap_or_default().to_ascii_lowercase();
        if let Some(script) = subtags.find(|tag| tag.len() == 4 && tag.chars().all(|c| c.is_ascii_alphabetic())) {
            return match script.to_ascii_lowercase().as_str() {
                "hans" | "hant" | "hani" | "hanb" | "hang" | "kore" => Some(FontScript::EastAsian),
                "jpan" | "hrkt" | "hira" | "kana" => Some(FontScript::Japanese),
                "thai" => Some(FontScript::Thai),
                "deva" => Some(FontScript::Devanagari),
                "beng" => Some(FontScript::Bengali),
                "guru" => Some(FontScript::Gurmukhi),
                "gujr" => Some(FontScript::Gujarati),
                "orya" => Some(FontScript::Odia),
                "taml" => Some(FontScript::Tamil),
                "telu" => Some(FontScript::Telugu),
                "knda" => Some(FontScript::Kannada),
                "mlym" => Some(FontScript::Malayalam),
                _ => None,
            };
        }
        match primary.as_str() {
            "zh" | "ko" | "yue" => Some(FontScript::EastAsian),
            "ja" => Some(FontScript::Japanese),
            "th" => Some(FontScript::Thai),
            "hi" | "mr" | "ne" | "sa" | "kok" | "mai" => Some(FontScript::Devanagari),
            "bn" | "as" => Some(FontScript::Bengali),
            "pa" => Some(FontScript::Gurmukhi),
            "gu" => Some(FontScript::Gujarati),
            "or" => Some(FontScript::Odia),
            "ta" => Some(FontScript::Tamil),
            "te" => Some(FontScript::Telugu),
            "kn" => Some(FontScript::Kannada),
            "ml" => Some(FontScript::Malayalam),
            _ => None,
        }
    }

    /// The scripts the regular face of `family` covers, read from its tables as the picker's script filter reads them;
    /// none when the catalog lacks the family or its face can't be read. Each call reads the face again.
    pub fn of_family(catalog: &Catalog, family: &str) -> Vec<FontScript> {
        scripts_of(catalog, family)
    }

    /// [`FontScript::of_family`] in a document's view of the catalog ([`Catalog::view`]): a family only the document
    /// holds has its scripts too.
    pub fn of_family_in(view: &CatalogView, family: &str) -> Vec<FontScript> {
        scripts_of(view, family)
    }
}

/// [`FontScript::of_family`] over `faces`.
fn scripts_of(faces: &(impl Faces + ?Sized), family: &str) -> Vec<FontScript> {
    let styles = faces.styles(family);
    regular_face(&styles).and_then(|face| read_scripts(faces, face, &mut |_| {})).unwrap_or_default()
}

/// Where a family's faces are looked up and read: the catalog, or a document's view of it.
pub(crate) trait Faces {
    /// The faces of `family`.
    fn styles(&self, family: &str) -> Vec<FaceInfo>;
    /// The data of `face`.
    fn face_data(&self, face: &FaceInfo) -> Result<FaceData, FontFileError>;
}

impl Faces for Catalog {
    fn styles(&self, family: &str) -> Vec<FaceInfo> {
        Catalog::styles(self, family)
    }

    fn face_data(&self, face: &FaceInfo) -> Result<FaceData, FontFileError> {
        Catalog::face_data(self, face)
    }
}

impl Faces for CatalogView {
    fn styles(&self, family: &str) -> Vec<FaceInfo> {
        CatalogView::styles(self, family)
    }

    fn face_data(&self, face: &FaceInfo) -> Result<FaceData, FontFileError> {
        CatalogView::face_data(self, face)
    }
}

/// The upright face nearest weight 400.
pub(crate) fn regular_face(faces: &[FaceInfo]) -> Option<&FaceInfo> {
    faces.iter().min_by_key(|f| (f.italic, (f.weight - 400.0).abs() as u32))
}

/// Whether a family name of the face is in any of `languages` (primary subtags, case-insensitive).
fn has_localized_language(face: &FaceInfo, languages: &[&str]) -> bool {
    face.localized_families.iter().any(|n| {
        n.language.as_deref().and_then(|l| l.split(['-', '_']).next()).is_some_and(|l| languages.iter().any(|wanted| l.eq_ignore_ascii_case(wanted)))
    })
}

/// Whether a family name of the face is in Japanese.
fn japanese_name(face: &FaceInfo) -> bool {
    has_localized_language(face, &["ja"])
}

/// Whether a family name of the face is in an East Asian language (`ja`, `zh`, or `ko`).
fn east_asian_name(face: &FaceInfo) -> bool {
    has_localized_language(face, &["ja", "zh", "ko"])
}

/// The JIS/Japan bit of `ulCodePageRange1`.
const JIS_CODE_PAGE: u32 = 1 << 17;
/// The five East Asian Windows code pages of `ulCodePageRange1`: JIS/Japan (17),
/// Simplified Chinese (18), Korean Wansung (19), Traditional Chinese (20), Korean Johab (21).
const EAST_ASIAN_CODE_PAGES: u32 = 0b1_1111 << 17;
/// The Hiragana (49), Katakana (50) and CJK Unified Ideographs (59) bits of `ulUnicodeRange2`, which holds bits 32 to 63.
const JAPANESE_RANGES: u32 = (1 << (49 - 32)) | (1 << (50 - 32)) | (1 << (59 - 32));
/// Hangul Syllables (56) plus [`JAPANESE_RANGES`].
const EAST_ASIAN_RANGES: u32 = JAPANESE_RANGES | (1 << (56 - 32));

/// The Indic scripts and the first code point of their Unicode block. Every block has its letter KA and vowel sign AA
/// at the same offsets.
const INDIC_BLOCKS: [(FontScript, u32); 9] = [
    (FontScript::Devanagari, 0x0900),
    (FontScript::Bengali, 0x0980),
    (FontScript::Gurmukhi, 0x0A00),
    (FontScript::Gujarati, 0x0A80),
    (FontScript::Odia, 0x0B00),
    (FontScript::Tamil, 0x0B80),
    (FontScript::Telugu, 0x0C00),
    (FontScript::Kannada, 0x0C80),
    (FontScript::Malayalam, 0x0D00),
];
const INDIC_KA: u32 = 0x15;
const INDIC_AA: u32 = 0x3E;

/// The data of `face` for reading its tables: a face the app carries in its binary is read in place, without a copy.
/// `seen` gets the bytes the read uses.
pub(crate) fn face_data(faces: &(impl Faces + ?Sized), face: &FaceInfo, seen: &mut dyn FnMut(&[u8])) -> Option<FaceData> {
    let data = faces.face_data(face).ok()?;
    seen(data.bytes());
    Some(data)
}

/// The scripts a face covers: Latin, the basic Latin letters in its `cmap`; East Asian, its East Asian Windows code
/// pages, CJK/kana/Hangul Unicode ranges, CJK ideographs in `cmap`, or a CJK localized name; Japanese, the JIS code
/// page, the kana or CJK Unicode ranges of its `OS/2` table, or a Japanese family name; Thai, ก and า in its `cmap`;
/// an Indic script, its letter KA and vowel sign AA in its `cmap` (no code page covers these scripts). `seen` gets the
/// bytes the read uses.
pub(crate) fn read_scripts(faces: &(impl Faces + ?Sized), face: &FaceInfo, seen: &mut dyn FnMut(&[u8])) -> Option<Vec<FontScript>> {
    let data = face_data(faces, face, seen)?;
    let font = FontRef::from_index(data.bytes(), data.index()).ok()?;
    let map = font.charmap();
    let mapped = |c: char| map.map(c).is_some();
    let latin = ('A'..='Z').chain('a'..='z').all(&mapped);
    let os2 = font.os2().ok();
    let ranges = os2.as_ref().map_or(0, |t| t.ul_unicode_range_2());
    let code_page_1 = os2.as_ref().and_then(|t| t.ul_code_page_range_1()).filter(|&p| p != 0).unwrap_or(face.code_pages[0]);
    let cjk_glyphs = ['中', '国', '日'].into_iter().all(&mapped);
    let east_asian = code_page_1 & EAST_ASIAN_CODE_PAGES != 0 || ranges & EAST_ASIAN_RANGES != 0 || cjk_glyphs || east_asian_name(face);
    let japanese = face.code_pages[0] & JIS_CODE_PAGE != 0 || ranges & JAPANESE_RANGES != 0 || japanese_name(face);
    let thai = ['\u{0E01}', '\u{0E32}'].into_iter().all(&mapped);
    let scripts = [(FontScript::Latin, latin), (FontScript::EastAsian, east_asian), (FontScript::Japanese, japanese), (FontScript::Thai, thai)];
    let indic = INDIC_BLOCKS.into_iter().map(|(script, block)| {
        let at = |offset: u32| char::from_u32(block + offset).is_some_and(&mapped);
        (script, at(INDIC_KA) && at(INDIC_AA))
    });
    Some(scripts.into_iter().chain(indic).filter_map(|(script, covered)| covered.then_some(script)).collect())
}

/// The class of a family from its regular face, `None` when the catalog lacks it.
pub fn class_of(catalog: &Catalog, family: &str) -> Option<FontClass> {
    class_from(&catalog.styles(family))
}

/// [`class_of`] in a document's view of the catalog ([`Catalog::view`]): a family only the document holds has its
/// class too.
pub fn class_of_in(view: &CatalogView, family: &str) -> Option<FontClass> {
    class_from(&view.styles(family))
}

/// The class of the family of `faces` from its regular face.
fn class_from(faces: &[FaceInfo]) -> Option<FontClass> {
    let face = regular_face(faces)?;
    classify(&face.family, face.family_class, face.panose, face.fixed_pitch)
}

/// Name fragments (lowercase) that mark a blackletter face; the tables have no class for it.
const BLACKLETTER: [&str; 7] = ["fraktur", "blackletter", "black letter", "textura", "old english", "schwabacher", "rotunda"];

/// Classify from the OS/2 `sFamilyClass` (high byte: the IBM class), the PANOSE digits, the
/// `post` fixed-pitch flag and, last, the family name.
pub(crate) fn classify(family: &str, family_class: i16, panose: [u8; 10], fixed_pitch: bool) -> Option<FontClass> {
    let name = family.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| name.contains(w));
    // Whole words of the name, so "Encode Sans" isn't read as a "code" font.
    let words: Vec<&str> = name.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect();
    // PANOSE Latin Text proportion 9 is monospaced.
    if fixed_pitch || (panose[0] == 2 && panose[3] == 9) {
        return Some(FontClass::Monospace);
    }
    if has(&BLACKLETTER) {
        return Some(FontClass::Blackletter);
    }
    // PANOSE family kind: 3 Latin Hand Written, 4 Latin Decoratives, 5 Latin Symbol.
    match panose[0] {
        3 => return Some(if family_class >> 8 == 10 { FontClass::Script } else { FontClass::Handwritten }),
        4 | 5 => return Some(FontClass::Decorative),
        _ => {}
    }
    match family_class >> 8 {
        // 4 is Clarendon: bracketed serifs (Georgia), not slabs.
        1..=4 | 7 => return Some(FontClass::Serif),
        5 => return Some(FontClass::SlabSerif),
        8 => return Some(FontClass::SansSerif),
        9 | 12 => return Some(FontClass::Decorative),
        10 => return Some(if has(&["hand", "marker", "brush", "pen", "chalk"]) { FontClass::Handwritten } else { FontClass::Script }),
        _ => {}
    }
    // PANOSE Latin Text serif style: 11-15 are sans (normal, obtuse, perpendicular, flared,
    // rounded); square (6) is a slab; the rest, the square coves (bracketed serifs, as Georgia's)
    // included, are serifs.
    if panose[0] == 2 {
        match panose[1] {
            11..=15 => return Some(FontClass::SansSerif),
            6 => return Some(FontClass::SlabSerif),
            2..=10 => return Some(FontClass::Serif),
            _ => {}
        }
    }
    // Last, the name.
    if words.iter().any(|w| matches!(*w, "mono" | "monospace" | "monospaced" | "code" | "courier") || w.starts_with("consol")) {
        Some(FontClass::Monospace)
    } else if has(&["slab"]) {
        Some(FontClass::SlabSerif)
    } else if has(&["sans", "grotesk", "grotesque", "gothic"]) {
        Some(FontClass::SansSerif)
    } else if has(&["serif", "roman", "garamond", "times", "bodoni", "baskerville", "caslon"]) {
        Some(FontClass::Serif)
    } else if has(&["hand", "marker", "brush", "chalk"]) {
        Some(FontClass::Handwritten)
    } else if has(&["script"]) {
        Some(FontClass::Script)
    } else {
        None
    }
}
