//! Reading face records from font files: the table directory and the `name`, `OS/2` and `fvar`
//! tables, never the whole file.

use std::path::{Path, PathBuf};

use skrifa::raw::{FileRef, TableProvider};
use skrifa::{MetadataProvider, string::StringId};
use unicode_normalization::UnicodeNormalization;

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
}

const MAX_AXES: usize = 64;
const MAX_INSTANCES: usize = 512;
/// The most faces read from a (possibly damaged) collection.
pub(crate) const MAX_FACES: u32 = 256;
/// The largest table the scan reads.
pub(crate) const MAX_TABLE: u32 = 1 << 20;

/// Lowercase NFC letters, digits and the marks that tell names apart (Thai tone marks), so `ก่า`
/// and `กา` stay distinct.
pub(crate) fn norm(s: &str) -> String {
    s.nfc().filter(|c| is_family_char(*c)).flat_map(char::to_lowercase).collect()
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

/// The longest name read from a font's `name` table, in characters.
const MAX_NAME_CHARS: usize = 128;
/// Maximum characters inspected from a single `name` record before trimming, so a hostile
/// 64 KB whitespace-only record cannot force O(32K) work per record.
const MAX_NAME_SCAN_CHARS: usize = MAX_NAME_CHARS * 2;
/// Maximum matching `name` records decoded for one `StringId` lookup.
pub(crate) const MAX_NAME_RECORD_DECODES: usize = 256;
/// Name records read per name ID. A font has one per platform and language, a few dozen at most;
/// a damaged or hostile `name` table can repeat a record tens of thousands of times.
const MAX_NAME_RECORDS: usize = 512;
/// Distinct strings, with their language, kept per name ID.
const MAX_NAMES: usize = 128;
/// Distinct legacy family and style pairs kept per face. The pairs are a product of two name
/// lists, so they get a budget of their own. Pairs past the cap are dropped in record order, so a
/// legacy family name that appears only in them gets no alias (intended: bounded work on hostile fonts).
const MAX_LEGACY_PAIRS: usize = 256;

/// Trim leading and trailing whitespace while bounding both inspected and stored characters so a
/// hostile 64K-character record never spends unbounded CPU or memory.
pub(crate) fn clean_name(chars: impl Iterator<Item = char>) -> Option<String> {
    let mut s: String = chars.take(MAX_NAME_SCAN_CHARS).skip_while(|c| c.is_whitespace()).take(MAX_NAME_CHARS).collect();
    s.truncate(s.trim_end().len());
    (!s.is_empty()).then_some(s)
}

/// Priority rank for Windows Unicode English `name` records: UCS-4 en-US, BMP en-US, then any
/// other Windows English sublanguage (primary language ID `0x0009`). Language IDs `>= 0x8000`
/// are OpenType format-1 `langTagRecord` indices, not Windows LCIDs.
pub(crate) fn win_english_rank(platform: u16, encoding: u16, language: u16) -> Option<u8> {
    match (platform, encoding, language) {
        (3, 10, 0x0409) => Some(0),
        (3, 1, 0x0409) => Some(1),
        (3, 10, l) if l < 0x8000 && (l & 0x03FF) == 0x0009 => Some(2),
        (3, 1, l) if l < 0x8000 && (l & 0x03FF) == 0x0009 => Some(3),
        _ => None,
    }
}

/// Best non-empty name string for `id` ranked by `rank_of` and filtered by `keep`, mirroring
/// `sfnt::name_string_pass`: only records that can improve the current rank are decoded, up to
/// [`MAX_NAME_RECORD_DECODES`] decodes.
fn best_name(
    font: &skrifa::FontRef<'_>,
    id: StringId,
    mut rank_of: impl FnMut(u16, u16, u16) -> Option<u8>,
    keep: impl Fn(&str) -> bool,
) -> Option<String> {
    let table = font.name().ok()?;
    let data = table.string_data();
    let mut best: Option<(u8, String)> = None;
    let mut decoded = 0usize;
    for rec in table.name_record().iter().filter(|r| r.name_id() == id) {
        let Some(rank) = rank_of(rec.platform_id(), rec.encoding_id(), rec.language_id()) else { continue };
        if best.as_ref().is_some_and(|(r, _)| *r <= rank) {
            continue;
        }
        if decoded >= MAX_NAME_RECORD_DECODES {
            break;
        }
        decoded += 1;
        let Some(clean) = rec.string(data).ok().and_then(|s| clean_name(s.chars())) else { continue };
        if !keep(&clean) {
            continue;
        }
        best = Some((rank, clean));
        if rank == 0 {
            break;
        }
    }
    best.map(|(_, s)| s)
}

/// Best non-empty Windows Unicode English string for `id` satisfying `keep`, if present.
fn win_english_name_filtered(font: &skrifa::FontRef<'_>, id: StringId, keep: impl Fn(&str) -> bool) -> Option<String> {
    best_name(font, id, win_english_rank, keep)
}

/// Bounded fallback when no Windows Unicode English record matches: ranks supported encodings
/// through [`crate::sfnt::FallbackRank`] (no longer using `LocalizedString::language()`) so
/// `scan` and `sfnt` share the same encoding filter, language ranks and format-1 tag budget.
fn fallback_english_name_filtered(font: &skrifa::FontRef<'_>, id: StringId, unicode_only: bool, keep: impl Fn(&str) -> bool) -> Option<String> {
    let raw = font.table_data(skrifa::Tag::new(b"name"))?;
    let mut ranker = crate::sfnt::FallbackRank::new(raw.as_bytes())?;
    best_name(font, id, |plat, enc, lang| if unicode_only && !matches!(plat, 0 | 3) { None } else { ranker.rank(plat, enc, lang) }, keep)
}

/// Best English name for one OpenType `name` ID: Windows Unicode English records first (so
/// UTF-16 Windows names beat stale Mac Roman records), falling back to bounded language ranking.
fn name_for_id(font: &skrifa::FontRef<'_>, id: StringId) -> Option<String> {
    win_english_name_filtered(font, id, |_| true).or_else(|| fallback_english_name_filtered(font, id, false, |_| true))
}

/// Best non-stale name for one OpenType `name` ID, applying platform preference after filtering
/// out aliases that still name a rejected stale typographic family: Unicode platforms (0 and 3)
/// first, falling back to all platforms only when no non-stale Unicode record exists.
fn non_stale_name_for_id(font: &skrifa::FontRef<'_>, id: StringId, rejected: Option<Rejected<'_>>, family: &str, style: &str) -> Option<String> {
    if rejected.is_none() {
        return name_for_id(font, id);
    }
    let keep = |text: &str| !is_stale_alias(text, rejected, family, style);
    win_english_name_filtered(font, id, keep)
        .or_else(|| fallback_english_name_filtered(font, id, true, keep))
        .or_else(|| fallback_english_name_filtered(font, id, false, keep))
}

fn collect_localized(table: &skrifa::raw::tables::name::Name<'_>, id: StringId, unicode_only: bool) -> Vec<(Option<String>, String)> {
    let mut out: Vec<(Option<String>, String)> = Vec::new();
    let records =
        table.name_record().iter().filter(|r| r.name_id() == id && (!unicode_only || matches!(r.platform_id(), 0 | 3))).take(MAX_NAME_RECORDS);
    for rec in records {
        let s = skrifa::string::LocalizedString::new(table, rec);
        let Some(text) = clean_name(s.chars()) else { continue };
        let entry = (s.language().map(str::to_owned), text);
        if !out.contains(&entry) {
            out.push(entry);
            if out.len() == MAX_NAMES {
                break;
            }
        }
    }
    out
}

/// Every distinct string of `id`, with its language, in the order the font lists them (at most
/// [`MAX_NAMES`], from the first [`MAX_NAME_RECORDS`] records). Prefers Unicode platforms (0 and 3)
/// when present so stale 1-byte Mac Roman records do not leak into Unicode fonts.
fn localized(font: &skrifa::FontRef<'_>, id: StringId) -> Vec<(Option<String>, String)> {
    let Ok(table) = font.name() else { return Vec::new() };
    let out = collect_localized(&table, id, true);
    if out.is_empty() { collect_localized(&table, id, false) } else { out }
}

fn collect_names_filtered(table: &skrifa::raw::tables::name::Name<'_>, id: StringId, unicode_only: bool, keep: impl Fn(&str) -> bool) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let records =
        table.name_record().iter().filter(|r| r.name_id() == id && (!unicode_only || matches!(r.platform_id(), 0 | 3))).take(MAX_NAME_RECORDS);
    for rec in records {
        let s = skrifa::string::LocalizedString::new(table, rec);
        let Some(text) = clean_name(s.chars()) else { continue };
        if keep(&text) && !out.contains(&text) {
            out.push(text);
            if out.len() == MAX_NAMES {
                break;
            }
        }
    }
    out
}

/// Every distinct non-empty string of `id`, ignoring language (at most [`MAX_NAMES`], from the
/// first [`MAX_NAME_RECORDS`] records), so many language tags sharing one text cannot crowd out
/// another. Prefers Unicode platforms (0 and 3) when present.
fn all_names(font: &skrifa::FontRef<'_>, id: StringId) -> Vec<String> {
    let Ok(table) = font.name() else { return Vec::new() };
    let out = collect_names_filtered(&table, id, true, |_| true);
    if out.is_empty() { collect_names_filtered(&table, id, false, |_| true) } else { out }
}

/// Every distinct non-stale string of `id`, preferring Unicode platforms (0 and 3) after
/// rejecting stale aliases so valid non-Unicode records survive when Unicode records are stale.
fn collect_non_stale_names(font: &skrifa::FontRef<'_>, id: StringId, rejected: Option<Rejected<'_>>, family: &str, style: &str) -> Vec<String> {
    let Ok(table) = font.name() else { return Vec::new() };
    let keep = |text: &str| !is_stale_alias(text, rejected, family, style);
    let out = collect_names_filtered(&table, id, true, keep);
    if out.is_empty() { collect_names_filtered(&table, id, false, keep) } else { out }
}

const RIBBI: &[&str] = &["regular", "normal", "bold", "italic", "oblique"];

fn is_ribbi_word(w: &str) -> bool {
    RIBBI.iter().any(|r| w.eq_ignore_ascii_case(r))
}

fn is_ribbi_style(style: &str) -> bool {
    let s = style.trim();
    s.split_whitespace().all(is_ribbi_word)
        || matches!(norm(s).as_str(), "" | "regular" | "normal" | "bold" | "italic" | "oblique" | "bolditalic" | "boldoblique")
}

fn is_family_char(c: char) -> bool {
    c.is_alphanumeric()
        || matches!(
            u32::from(c),
            0x0300..=0x036F
                | 0x0591..=0x05BD
                | 0x05BF
                | 0x05C1..=0x05C2
                | 0x05C4..=0x05C5
                | 0x05C7
                | 0x0610..=0x061A
                | 0x064B..=0x065F
                | 0x0670
                | 0x06D6..=0x06DC
                | 0x06DF..=0x06E4
                | 0x06E7..=0x06E8
                | 0x06EA..=0x06ED
                | 0x08D3..=0x08FF
                | 0x0E31
                | 0x0E34..=0x0E3A
                | 0x0E47..=0x0E4E
                | 0x0EB1
                | 0x0EB4..=0x0EB9
                | 0x0EBC
                | 0x0EC8..=0x0ECE
                | 0x1AB0..=0x1AFF
                | 0x1DC0..=0x1DFF
                | 0xFE20..=0xFE2F
        )
}

/// The substring of NFC-normalized `s` following the leading family characters whose normalized
/// form equals `norm_prefix`, or `None` if `s` does not start with `norm_prefix`.
fn suffix_after_prefix(s: &str, norm_prefix: &str) -> Option<String> {
    if norm_prefix.is_empty() {
        return None;
    }
    let nfc: String = s.nfc().collect();
    let mut matched = 0;
    for (idx, c) in nfc.char_indices() {
        if !is_family_char(c) {
            continue;
        }
        for lc in c.to_lowercase() {
            if norm_prefix.get(matched..)?.starts_with(lc) {
                matched += lc.len_utf8();
            } else {
                return None;
            }
        }
        if matched == norm_prefix.len() {
            return nfc.get(idx + c.len_utf8()..).map(str::to_owned);
        }
    }
    None
}

/// Whether `full` starts with the normalized family `norm_family` ending at a word boundary: the
/// end, a separator, a lowercase-to-capital step or an ASCII digit/non-digit step. So `Acme B` is
/// not read inside `Acme Bold`, while `Family Pro` is inside `Family Pro Regular`.
fn starts_with_family_word(full: &str, norm_family: &str) -> bool {
    let Some(rest) = suffix_after_prefix(full, norm_family) else { return false };
    let Some(next) = rest.chars().next() else { return true };
    if !is_family_char(next) {
        return true;
    }
    let nfc: String = full.nfc().collect();
    let prev = nfc.strip_suffix(rest.as_str()).and_then(|head| head.chars().next_back());
    prev.is_some_and(|p| (p.is_lowercase() && next.is_uppercase()) || p.is_ascii_digit() != next.is_ascii_digit())
}

fn full_name_confirms_typographic(id4: Option<&str>, n16: &str, n1: &str) -> bool {
    id4.is_some_and(|full| starts_with_family_word(full, n16) && !norm(full).starts_with(n1))
}

fn has_same_subfamily(id2: Option<&str>, id17: Option<&str>) -> bool {
    id17.is_none_or(|s17| norm(id2.unwrap_or("Regular")) == norm(s17))
}

fn suffix_matches_subfamily(suffix: &str, id1: &str, id2: Option<&str>, id17: Option<&str>) -> bool {
    let nsuf = norm(suffix);
    let Some(target) = id17.or(id2).map(norm).filter(|s| !s.is_empty()) else { return false };
    if nsuf.is_empty() {
        return false;
    }
    if nsuf == target {
        return true;
    }
    if id17.is_some() && id2.map(norm).is_some_and(|n2| !n2.is_empty() && format!("{nsuf}{n2}") == target) {
        return true;
    }
    (30..=31).contains(&id1.encode_utf16().count()) && target.starts_with(&nsuf)
}

fn is_subsequence(needle: &str, haystack: &str) -> bool {
    let mut hay = haystack.chars();
    needle.chars().all(|c| hay.any(|h| h == c))
}

fn style_word_abbrevs(word: &str) -> &'static [&'static str] {
    match word {
        "roman" => &["rg", "reg", "rm", "rom", "roman"],
        "regular" => &["rg", "reg", "regular"],
        "normal" => &["nm", "nrm", "rg", "reg", "normal"],
        "italic" => &["it", "ita", "ital", "italic", "ob", "obl"],
        "oblique" => &["ob", "obl", "oblique", "it", "ita"],
        "bold" => &["bd", "bld", "bold"],
        "semibold" => &["sb", "smb", "smbd", "semibold"],
        "demibold" => &["db", "dmb", "dmbd", "demibold"],
        "extrabold" => &["xb", "eb", "xbd", "ebd", "extrabold"],
        "ultrabold" => &["ub", "ubd", "ultrabold"],
        "light" => &["lt", "lgt", "light"],
        "semilight" => &["sl", "slt", "semilight"],
        "extralight" => &["xl", "el", "xlt", "elt", "extralight"],
        "ultralight" => &["ul", "ult", "ultralight"],
        "medium" => &["md", "med", "medium"],
        "thin" => &["th", "thn", "thin"],
        "black" => &["bk", "blk", "black"],
        "heavy" => &["hv", "hvy", "heavy"],
        "book" => &["bk", "book"],
        "condensed" => &["cn", "cnd", "cond", "condensed"],
        "semicondensed" => &["scn", "scnd", "semicondensed"],
        "extracondensed" => &["xcn", "ecn", "extracondensed"],
        "ultracondensed" => &["ucn", "ultracondensed"],
        "extended" => &["ex", "ext", "extended"],
        "expanded" => &["ex", "exp", "expanded"],
        "narrow" => &["nr", "nar", "narrow"],
        "wide" => &["wd", "wide"],
        _ => &[],
    }
}

fn match_word_abbrevs(abbr: &str, words: &[String], matched_any: bool) -> bool {
    if abbr.is_empty() {
        return matched_any;
    }
    let Some((first, rest_words)) = words.split_first() else {
        return false;
    };
    if abbr.strip_prefix(first.as_str()).is_some_and(|after| match_word_abbrevs(after, rest_words, true)) {
        return true;
    }
    if style_word_abbrevs(first).iter().any(|cand| abbr.strip_prefix(cand).is_some_and(|after| match_word_abbrevs(after, rest_words, true))) {
        return true;
    }
    if let Some((second, tail_words)) = rest_words.split_first() {
        let joined = format!("{first}{second}");
        return style_word_abbrevs(&joined)
            .iter()
            .any(|cand| abbr.strip_prefix(cand).is_some_and(|after| match_word_abbrevs(after, tail_words, true)));
    }
    false
}

fn matches_abbreviated_style_words(abbr: &str, style_words_str: &str) -> bool {
    if abbr.is_empty() || !abbr.is_ascii() {
        return false;
    }
    let words: Vec<String> = style_words_str
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty())
        .take(6)
        .flat_map(|w| split_compound_style(&w.to_ascii_lowercase()))
        .take(MAX_STYLE_WORDS)
        .collect();
    !words.is_empty() && match_word_abbrevs(abbr, &words, false)
}

const MAX_STYLE_WORDS: usize = 8;

/// Splits a compact style token such as `bolditalic` (from ID 17 `BoldItalic`) into its style
/// words (`bold`, `italic`), so it abbreviates exactly like the spaced `Bold Italic`. A token that
/// is not wholly made of known style words is returned unchanged.
fn split_compound_style(token: &str) -> Vec<String> {
    const MAX_LEN: usize = 64;
    let len = token.len();
    if !token.is_ascii() || len == 0 || len > MAX_LEN {
        return vec![token.to_owned()];
    }
    let mut prev = [None::<usize>; MAX_LEN + 1];
    let mut reach = [false; MAX_LEN + 1];
    reach[0] = true;
    for i in 0..len {
        if !reach[i] {
            continue;
        }
        for atom in STYLE_ATOMS {
            let end = i + atom.len();
            if end <= len && !reach[end] && token.get(i..end) == Some(*atom) {
                reach[end] = true;
                prev[end] = Some(i);
            }
        }
    }
    if !reach[len] {
        return vec![token.to_owned()];
    }
    let mut words = Vec::new();
    let mut end = len;
    while end > 0 {
        let Some(start) = prev[end] else { return vec![token.to_owned()] };
        words.push(token[start..end].to_owned());
        end = start;
    }
    words.reverse();
    words
}

fn strip_leading_digits<'a>(s: &'a str, digits: &str) -> Option<&'a str> {
    let trimmed = s.trim_start_matches(|c: char| !c.is_ascii_alphanumeric());
    let rest = trimmed.strip_prefix(digits)?;
    Some(rest.trim_start_matches(|c: char| !c.is_ascii_alphanumeric()))
}

fn hyphen_tail_matches_style(tail: &str, id17: Option<&str>) -> bool {
    if !tail.is_ascii() || tail.is_empty() || tail.chars().any(char::is_whitespace) {
        return false;
    }
    if is_compact_style_token(tail) {
        return true;
    }
    let Some(id17_raw) = id17 else { return false };
    let n17 = norm(id17_raw);
    let nt = norm(tail);
    if nt.is_empty() || n17.is_empty() {
        return false;
    }
    let digit_len = nt.bytes().take_while(u8::is_ascii_digit).count();
    if digit_len > 0 {
        let digits = &nt[..digit_len];
        if !n17.starts_with(digits) || n17.as_bytes().get(digit_len).is_some_and(u8::is_ascii_digit) {
            return false;
        }
        let tail_rest = &nt[digit_len..];
        if tail_rest.is_empty() {
            return true;
        }
        let Some(style_rest) = strip_leading_digits(id17_raw, digits) else { return false };
        return matches_abbreviated_style_words(tail_rest, style_rest);
    }
    matches_abbreviated_style_words(&nt, id17_raw)
}

fn legacy_base_abbreviates(id1: &str, id17: Option<&str>, n16: &str) -> bool {
    let base = if let Some(n17) = id17.map(norm).filter(|s| !s.is_empty())
        && let Some(stripped) = norm(id1).strip_suffix(&n17)
        && !stripped.is_empty()
    {
        stripped.to_owned()
    } else if let Some((h, t)) = id1.rsplit_once('-')
        && !h.is_empty()
        && hyphen_tail_matches_style(t, id17)
    {
        norm(h)
    } else {
        norm(id1)
    };
    if base.chars().count() < 3 || base.chars().next() != n16.chars().next() {
        return false;
    }
    if n16.starts_with(&base) && !(30..=31).contains(&id1.encode_utf16().count()) {
        return false;
    }
    is_subsequence(&base, n16)
}

/// OpenType `name` table fields consulted when deciding whether name ID 16 is authoritative.
pub(crate) struct NameFields<'a> {
    pub id16: &'a str,
    pub id1: &'a str,
    pub id2: Option<&'a str>,
    pub id17: Option<&'a str>,
    pub id4: Option<&'a str>,
    pub has_named_instances: bool,
}

/// Whether a font's typographic family name (name ID 16) agrees with its legacy family name
/// (name ID 1), rather than being a stale parent-family string left behind when a font was forked
/// (e.g. `TH SarabunIT๙` carrying its ancestor's `id16 = "TH SarabunPSK"`).
pub(crate) fn typographic_family_matches(fields: &NameFields<'_>) -> bool {
    if fields.id1.eq_ignore_ascii_case(fields.id16) {
        return true;
    }
    let (n16, n1) = (norm(fields.id16), norm(fields.id1));
    if n16.is_empty() || n1.is_empty() {
        return false;
    }
    if n1 == n16 {
        return true;
    }
    if let Some(rest) = suffix_after_prefix(fields.id1, &n16) {
        let suffix = rest.trim_start_matches(|c: char| !is_family_char(c));
        if suffix.is_empty() {
            return true;
        }
        // Variable fonts with a non-RIBBI default instance often omit name ID 17 while placing
        // all styles in `fvar` named instances (e.g. id1 = "MyVar Light", id16 = "MyVar", or
        // id1 = "Test Gothic W3", id2 = "W3", id16 = "Test Gothic").
        if fields.has_named_instances && fields.id17.is_none() {
            return suffix_matches_subfamily(suffix, fields.id1, fields.id2, fields.id17) || is_style_suffix(suffix);
        }
        let style_for_check = fields.id17.or(fields.id2).unwrap_or("Regular");
        if !has_same_subfamily(fields.id2, fields.id17) || !is_ribbi_style(style_for_check) {
            return suffix_matches_subfamily(suffix, fields.id1, fields.id2, fields.id17) || is_style_suffix(suffix);
        }
        return is_ribbi_style(suffix);
    }
    if n16.starts_with(&n1) {
        // Accept a shortened legacy alias confirmed by the face's full name; reject when ID 4
        // explicitly identifies the shorter legacy family (a fork rather than GDI truncation).
        // When ID 4 is absent (or names neither), allow the 30..=31 UTF-16 Windows GDI cap.
        if fields.id4.is_some_and(|full| starts_with_family_word(full, &n16)) {
            return true;
        }
        if fields.id4.is_some_and(|full| norm(full).starts_with(&n1)) {
            return false;
        }
        return (30..=31).contains(&fields.id1.encode_utf16().count());
    }
    if full_name_confirms_typographic(fields.id4, &n16, &n1) {
        return true;
    }
    if has_same_subfamily(fields.id2, fields.id17) {
        return false;
    }
    legacy_base_abbreviates(fields.id1, fields.id17, &n16)
}

const STYLE_ATOMS: &[&str] = &[
    "ultracondensed",
    "extracondensed",
    "semicondensed",
    "ultraexpanded",
    "extraexpanded",
    "semiexpanded",
    "extralight",
    "ultralight",
    "extrabold",
    "ultrabold",
    "extrablack",
    "ultrablack",
    "condensed",
    "expanded",
    "extended",
    "semilight",
    "demilight",
    "semibold",
    "demibold",
    "hairline",
    "regular",
    "oblique",
    "normal",
    "italic",
    "medium",
    "narrow",
    "roman",
    "light",
    "black",
    "heavy",
    "book",
    "bold",
    "thin",
    "wide",
];

fn is_compact_style_token(token: &str) -> bool {
    const MAX_LEN: usize = 64;
    let len = token.len();
    if !token.is_ascii() || len == 0 || len > MAX_LEN {
        return false;
    }
    let mut dp = [false; MAX_LEN + 1];
    dp[0] = true;
    for i in 0..len {
        if !dp[i] {
            continue;
        }
        for atom in STYLE_ATOMS {
            let end = i + atom.len();
            if end <= len && token.get(i..end).is_some_and(|s| s.eq_ignore_ascii_case(atom)) {
                dp[end] = true;
            }
        }
    }
    dp[len]
}

fn is_style_suffix(s: &str) -> bool {
    let trimmed = s.trim_matches(|c: char| !is_family_char(c));
    if trimmed.is_empty() {
        return true;
    }
    trimmed.split(|c: char| !is_family_char(c)).filter(|w| !w.is_empty()).all(is_compact_style_token)
}

fn canonical_style_norm(s: &str) -> String {
    norm(s).replace("oblique", "italic").replace("roman", "regular").replace("normal", "regular")
}

/// A typographic family (name ID 16) rejected as stale, with the subfamily (ID 17) it came with.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Rejected<'a> {
    pub family: &'a str,
    pub style: Option<&'a str>,
}

/// Whether `alias` still names a rejected stale typographic family (rather than `family`), so it
/// must be dropped from full/PostScript lookup tables to avoid hijacking the parent family. Keeps
/// aliases that identify the resolved fork itself (e.g. `"GarudaBook-Regular"` or
/// `"GarudaBook-Oblique"` for fork `"Garuda Book"` with rejected `"Garuda"`, or `"Acme-Light"` for
/// fork `"Acme-Light"`), as well as ASCII-transliterated fork PostScript names such as
/// `"GarudaIT9-Regular"`. Also treats aliases carrying the rejected family's own subfamily
/// (`"Garuda-55Roman"` for rejected `"Garuda"` / `"55 Roman"`) as stale.
pub(crate) fn is_stale_alias(alias: &str, rejected: Option<Rejected<'_>>, family: &str, style: &str) -> bool {
    let Some(stale) = rejected else { return false };
    let (ns, nf) = (norm(stale.family), norm(family));
    if ns.is_empty() || ns == nf {
        return false;
    }
    let na = norm(alias);
    let nstyle = canonical_style_norm(style);
    if na != ns
        && !nf.is_empty()
        && let Some(fork_rest) = suffix_after_prefix(alias, &nf)
    {
        let nr = canonical_style_norm(&fork_rest);
        if nr.is_empty() || (!nstyle.is_empty() && nr == nstyle) {
            return false;
        }
    }
    let Some(rest) = suffix_after_prefix(alias, &ns) else { return false };
    let nrest = canonical_style_norm(&rest);
    is_style_suffix(&rest)
        || (!nstyle.is_empty() && nrest == nstyle)
        || stale.style.map(canonical_style_norm).is_some_and(|n| !n.is_empty() && n == nrest)
}

/// Whether `font` has a named instance as skrifa reads `fvar`: the one test both readers use.
pub(crate) fn has_named_instances(font: &skrifa::FontRef<'_>) -> bool {
    font.named_instances().iter().next().is_some()
}

struct ResolvedNames {
    family: String,
    style: String,
    id1: Option<String>,
    id2: Option<String>,
    id4: Option<String>,
    use_typographic: bool,
    rejected_id16: Option<String>,
    rejected_id17: Option<String>,
}

impl ResolvedNames {
    fn rejected(&self) -> Option<Rejected<'_>> {
        self.rejected_id16.as_deref().map(|family| Rejected { family, style: self.rejected_id17.as_deref() })
    }
}

fn resolve_names(font: &skrifa::FontRef<'_>) -> Option<ResolvedNames> {
    let id16 = name_for_id(font, StringId::TYPOGRAPHIC_FAMILY_NAME);
    let id1 = name_for_id(font, StringId::FAMILY_NAME);
    let id17 = name_for_id(font, StringId::TYPOGRAPHIC_SUBFAMILY_NAME);
    let id2 = name_for_id(font, StringId::SUBFAMILY_NAME);
    let id4 = name_for_id(font, StringId::FULL_NAME);
    let has_named_instances = has_named_instances(font);
    let use_typographic = id16.as_deref().is_some_and(|t| {
        id1.as_deref().is_none_or(|l| {
            typographic_family_matches(&NameFields {
                id16: t,
                id1: l,
                id2: id2.as_deref(),
                id17: id17.as_deref(),
                id4: id4.as_deref(),
                has_named_instances,
            })
        })
    });
    let rejected_id16 = (!use_typographic).then(|| id16.clone()).flatten();
    let rejected_id17 = rejected_id16.as_ref().and(id17.clone());
    let family = if use_typographic { id16? } else { id1.clone().or(id16)? };
    let style = if rejected_id16.is_some() { id2.clone().or(id17) } else { id17.or_else(|| id2.clone()) };
    Some(ResolvedNames { family, style: style.unwrap_or_else(|| "Regular".into()), id1, id2, id4, use_typographic, rejected_id16, rejected_id17 })
}

fn build_legacy_pairs(legacy_family: &[(Option<String>, String)], legacy_style: &[(Option<String>, String)]) -> Vec<(String, String)> {
    // Sorted and distinct; the budget counts distinct pairs, so repeats across languages do not
    // crowd out real ones.
    let mut legacy_pairs: std::collections::BTreeSet<(String, String)> = std::collections::BTreeSet::new();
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
    legacy_pairs.into_iter().collect()
}

fn build_name_keys(
    font: &skrifa::FontRef<'_>,
    resolved: &ResolvedNames,
    full_name: Option<&str>,
    postscript_name: Option<&str>,
) -> (Vec<LocalizedName>, Keys) {
    let has_typo_family = resolved.use_typographic;
    let typo_family = if has_typo_family { localized(font, StringId::TYPOGRAPHIC_FAMILY_NAME) } else { Vec::new() };
    let typo_style = if resolved.rejected_id16.is_none() { all_names(font, StringId::TYPOGRAPHIC_SUBFAMILY_NAME) } else { Vec::new() };
    let legacy_family = localized(font, StringId::FAMILY_NAME);
    let legacy_style = localized(font, StringId::SUBFAMILY_NAME);

    let family_records = if has_typo_family { &typo_family } else { &legacy_family };
    // A language the typographic records leave out keeps its legacy name (`宋体` beside an English-only typographic `SimSun`).
    let legacy_only = legacy_family.iter().filter(|(language, _)| has_typo_family && !typo_family.iter().any(|(l, _)| l == language));
    let mut localized_families: Vec<LocalizedName> = Vec::new();
    for (language, n) in family_records.iter().chain(legacy_only) {
        if *n != resolved.family && !localized_families.iter().any(|l| l.name == *n) {
            localized_families.push(LocalizedName { language: language.clone(), name: n.clone() });
        }
    }
    let mut families: Vec<String> =
        std::iter::once(resolved.family.as_str()).chain(family_records.iter().map(|(_, f)| f.as_str())).map(norm).collect();
    // A legacy style names the face beside its legacy family only when the font has a
    // typographic style: every weight of `Hiragino Sans` is `Regular` in its own legacy family.
    let style_names: Vec<String> = if typo_style.is_empty() { legacy_style.iter().map(|(_, s)| s.clone()).collect() } else { typo_style };
    let mut styles: Vec<String> = std::iter::once(resolved.style.as_str()).chain(style_names.iter().map(String::as_str)).map(norm).collect();
    let legacy = if has_typo_family { build_legacy_pairs(&legacy_family, &legacy_style) } else { Vec::new() };

    let rejected = resolved.rejected();
    let mut postscript: Vec<String> =
        collect_non_stale_names(font, StringId::POSTSCRIPT_NAME, rejected, &resolved.family, &resolved.style).iter().map(|n| norm(n)).collect();
    let mut full_names: Vec<String> =
        collect_non_stale_names(font, StringId::FULL_NAME, rejected, &resolved.family, &resolved.style).iter().map(|n| norm(n)).collect();
    // `collect_non_stale_names` is capped; the names `FaceInfo` reports stay findable even when the cap cut them.
    postscript.extend(postscript_name.map(norm));
    full_names.extend(full_name.map(norm));
    for v in [&mut families, &mut styles, &mut full_names, &mut postscript] {
        sort_dedup(v);
    }
    (localized_families, Keys { families, styles, legacy, full_names, postscript })
}

fn sort_dedup(v: &mut Vec<String>) {
    v.retain(|k| !k.is_empty());
    v.sort();
    v.dedup();
}

/// The faces `font` (face `index` of its file) offers: the face itself, then the named instances
/// of a variable font. Empty when it has no family name.
pub(crate) fn font_faces(font: &skrifa::FontRef<'_>, outlines: Outlines, index: u32, path: Option<&Path>, source: Source) -> Vec<Face> {
    let Some(resolved) = resolve_names(font) else { return vec![] };
    let rejected = resolved.rejected();
    let full_name = if rejected.is_some() {
        non_stale_name_for_id(font, StringId::FULL_NAME, rejected, &resolved.family, &resolved.style)
    } else {
        resolved.id4.clone()
    };
    let postscript_name = non_stale_name_for_id(font, StringId::POSTSCRIPT_NAME, rejected, &resolved.family, &resolved.style);
    let (localized_families, mut keys) = build_name_keys(font, &resolved, full_name.as_deref(), postscript_name.as_deref());

    let os2 = font.os2().ok();
    let weight = os2
        .as_ref()
        .map(|t| t.us_weight_class())
        .map(|w| if (1..10).contains(&w) { w * 100 } else { w })
        .filter(|w| (1..=1000).contains(w))
        .map_or_else(|| style_weight(&resolved.style), f32::from);
    let width = os2.as_ref().and_then(|t| width_class_percent(t.us_width_class())).unwrap_or_else(|| style_width(&resolved.style));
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
    let legacy_pair =
        resolved.use_typographic.then(|| resolved.id1.clone()).flatten().filter(|f| *f != resolved.family).map(|f| (f, resolved.id2.clone()));

    let info = FaceInfo {
        family: resolved.family.clone(),
        style: resolved.style.clone(),
        legacy_family: legacy_pair.as_ref().map(|(f, _)| f.clone()),
        legacy_style: legacy_pair.and_then(|(_, s)| s),
        localized_families,
        full_name,
        postscript_name,
        weight,
        width,
        italic: selection_italic || style_italic(&resolved.style),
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
    };
    let instances = named_instances(font, &info, &mut keys, rejected);
    std::iter::once(Face { info, keys }).chain(instances).collect()
}

/// The named instances of a variable face (its `fvar` table) as faces of its family, without the
/// default instance (the face itself) and without names already taken. The default instance's
/// name, when it isn't the face's style (a face `Regular` whose default instance is `Book`), names
/// the face too. Damaged tables give fewer instances or none.
fn named_instances(font: &skrifa::FontRef<'_>, face: &FaceInfo, keys: &mut Keys, rejected: Option<Rejected<'_>>) -> Vec<Face> {
    let axes = font.axes();
    if axes.is_empty() || axes.len() > MAX_AXES {
        return vec![];
    }
    let tags: Vec<[u8; 4]> = axes.iter().map(|a| a.tag().to_be_bytes()).collect();
    let defaults: Vec<f32> = axes.iter().map(|a| a.default_value()).collect();
    // Instances without a PostScript name of their own are named `<prefix>-<style>` (Adobe
    // Technical Note #5902).
    let prefix = non_stale_name_for_id(font, StringId::VARIATIONS_POSTSCRIPT_NAME_PREFIX, rejected, &face.family, &face.style)
        .unwrap_or_else(|| face.family.replace(' ', ""));
    let mut taken = vec![norm(&face.style)];
    let mut out = Vec::new();
    for inst in font.named_instances().iter().take(MAX_INSTANCES) {
        let coords: Vec<f32> = inst.user_coords().take(MAX_AXES).collect();
        if coords.len() != tags.len() || coords.iter().any(|c| !c.is_finite()) {
            continue;
        }
        let Some(style) = name_for_id(font, inst.subfamily_name_id()) else { continue };
        let ns = norm(&style);
        if ns.is_empty() || taken.contains(&ns) {
            continue;
        }
        let ps_default = format!("{prefix}-{}", style.replace(' ', ""));
        let valid_ps_default = (!is_stale_alias(&ps_default, rejected, &face.family, &style)).then_some(ps_default);
        taken.push(ns.clone());
        if coords.iter().zip(&defaults).all(|(c, d)| (c - d).abs() < 1e-3) {
            keys.styles.push(ns);
            keys.postscript.extend(valid_ps_default.as_deref().map(norm));
            continue;
        }
        let axis = |tag: &[u8; 4]| tags.iter().zip(&coords).find(|(t, _)| *t == tag).map(|(_, v)| *v);
        let weight = axis(b"wght").map_or_else(|| style_weight(&style), |w| w.clamp(1.0, 1000.0));
        let width = axis(b"wdth").map_or_else(|| style_width(&style), |w| w.clamp(25.0, 400.0));
        let italic = style_italic(&style) || axis(b"ital").is_some_and(|v| v >= 0.5) || axis(b"slnt").is_some_and(|v| v != 0.0);
        let own_ps = inst.postscript_name_id().and_then(|id| non_stale_name_for_id(font, id, rejected, &face.family, &style));
        let mut styles: Vec<String> = std::iter::once(style.clone()).chain(all_names(font, inst.subfamily_name_id())).map(|s| norm(&s)).collect();
        let mut postscript: Vec<String> = inst
            .postscript_name_id()
            .map(|id| collect_non_stale_names(font, id, rejected, &face.family, &style))
            .unwrap_or_default()
            .iter()
            .map(|n| norm(n))
            .collect();
        postscript.extend(valid_ps_default.as_deref().map(norm));
        postscript.extend(own_ps.as_deref().map(norm));
        sort_dedup(&mut styles);
        sort_dedup(&mut postscript);
        let info = FaceInfo {
            style,
            legacy_family: None,
            legacy_style: None,
            full_name: None,
            postscript_name: own_ps.or(valid_ps_default),
            weight,
            width,
            italic,
            variations: tags.iter().copied().zip(coords.iter().copied()).collect(),
            ..face.clone()
        };
        let keys = Keys { families: keys.families.clone(), styles, legacy: vec![], full_names: vec![], postscript };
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
        .flat_map(|(i, outlines, f)| font_faces(&f, outlines, i, path, source))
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
    match std::fs::File::open(path) {
        Ok(file) => reader_faces(file, MAX_FACES, max_read, path, source),
        Err(_) => vec![],
    }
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
            Some(font_faces(&skrifa::FontRef::new(&font).ok()?, outlines, index, Some(path), source))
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
