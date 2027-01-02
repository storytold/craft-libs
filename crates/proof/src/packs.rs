//! Installed Language packs: a language's spelling dictionary, hyphenation patterns and licence
//! texts, downloaded and unpacked by the app's font store (craft-libs `craft-font-store`, item
//! kind `language-pack`) and read here at runtime.
//!
//! The packs folder ([`set_packs_dir`]) holds one folder per pack, named by its locale (lowercase
//! BCP 47: `nl`, `pt-br`, `sr-latn`), laid out like the pack archive's root:
//!
//! ```text
//! <packs folder>/<locale>/pack.toml        locale, name, licence, class, sources
//!                        /spelling.aff     Hunspell affix file      (optional)
//!                        /spelling.dic     Hunspell word list       (optional)
//!                        /hyphenation.pat  TeX/Liang patterns       (optional)
//!                        /LICENCES/<file>  the upstream licence texts
//! ```
//!
//! Lookup order for a language's spelling: the dictionaries folder, then an installed pack, then
//! the system's Hunspell dictionaries, then (English only) the core word list built into the
//! crate. For hyphenation: an installed pack, then the patterns embedded at build time.
//!
//! Every file is size-capped and read only when it is a regular file (never through a symbolic
//! link); a pack whose `pack.toml` is missing, unreadable or names a path outside the pack is
//! skipped and reported by [`load_errors`]. Nothing here panics on a hostile pack.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, PoisonError, RwLock, RwLockReadGuard, RwLockWriteGuard};

use crate::lang::ProofLang;
use crate::patterns::Patterns;

/// The base name of a pack's Hunspell pair (`spelling.aff`, `spelling.dic`).
pub(crate) const SPELLING: &str = "spelling";
/// A pack's hyphenation patterns.
const HYPHENATION: &str = "hyphenation.pat";
const NONSTANDARD: &str = "hyphenation.nonstandard";

/// Data supplied by explicitly selected Language packs at build time (also on WASM).
pub(crate) struct EmbeddedPack {
    pub locale: &'static str,
    pub aff: &'static [u8],
    pub dic: &'static [u8],
    pub patterns: &'static str,
    pub nonstandard: &'static str,
}
/// Look up an embedded resource for the requested locale and its fallback.
pub(crate) fn embedded(names: &[String], accepts: impl Fn(&EmbeddedPack) -> bool) -> Vec<&'static EmbeddedPack> {
    embedded_in(crate::data::PACKS, names, accepts)
}
/// Find an embedded resource in a supplied pack table using locale fallback.
pub(crate) fn embedded_in<'a>(packs: &'a [EmbeddedPack], names: &[String], accepts: impl Fn(&EmbeddedPack) -> bool) -> Vec<&'a EmbeddedPack> {
    names.iter().filter_map(|n| packs.iter().find(|p| p.locale == n.replace('_', "-").to_ascii_lowercase() && accepts(p))).collect()
}

/// Embedded spelling dictionaries follow installed packs' aliases, then same-language/script regions.
pub(crate) fn embedded_spelling_in<'a>(table: &'a [EmbeddedPack], names: &[&str]) -> Vec<&'a EmbeddedPack> {
    let locales = locales_for(names);
    let mut out = embedded_in(table, &locales, |pack| !pack.dic.is_empty());
    for pack in table.iter().filter(|pack| !pack.dic.is_empty()) {
        if locales.iter().any(|locale| same_pack_language(locale, pack.locale)) && !out.iter().any(|selected| selected.locale == pack.locale) {
            out.push(pack);
        }
    }
    out
}

/// Most languages whose pack patterns are remembered (a document may tag thousands).
const MAX_HYPHENATION_LOOKUPS: usize = 256;
/// The memory budget of the remembered pack patterns, in estimated bytes ([`pattern_bytes`]):
/// a pack's patterns may be as large as a dictionary (64 MB of file), and up to
/// [`MAX_HYPHENATION_LOOKUPS`] of them are kept, so they get a budget of their own, as the
/// dictionaries do (`pack_lang::MAX_LOADED_BYTES`).
const MAX_HYPHENATION_BYTES: u64 = 256 << 20;
/// Estimated memory per pattern (its packed key, its values and the map's own room).
const BYTES_PER_PATTERN: u64 = 64;
/// A pack's description.
const PACK_TOML: &str = "pack.toml";
/// A pack's licence texts.
const LICENCES: &str = "LICENCES";
/// Largest `pack.toml` read.
const MAX_PACK_TOML: u64 = 1 << 20;
/// Largest licence file read.
const MAX_LICENCE: u64 = 4 << 20;
/// Most licence files read from one pack.
const MAX_LICENCE_FILES: usize = 64;
/// Most packs read from the packs folder.
const MAX_PACKS: usize = 1024;
/// Longest locale tag.
const MAX_LOCALE: usize = 35;

/// An installed Language pack.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstalledPack {
    /// Lowercase BCP 47 tag (`nl`, `pt-br`), also the pack's folder name.
    pub locale: String,
    /// The language's own name (`Nederlands`); the locale when `pack.toml` gives none.
    pub name: String,
    /// SPDX licence expression of the pack's data.
    pub licence: String,
    /// The pack's folder.
    pub path: PathBuf,
}

/// What a scan of the packs folder found, with what each pack holds.
#[derive(Default)]
struct Scan {
    packs: Vec<(InstalledPack, Holds)>,
    /// (locale or folder name, reason) of each pack that was skipped.
    errors: Vec<(String, String)>,
}

#[derive(Clone, Copy, Default)]
struct Holds {
    spelling: bool,
    hyphenation: bool,
}

struct State {
    dir: Option<PathBuf>,
    scan: Option<Arc<Scan>>,
    /// Each language's pack patterns once looked up (`None`: no pack has them), at most
    /// [`MAX_HYPHENATION_LOOKUPS`] languages and [`MAX_HYPHENATION_BYTES`] (cleared when full).
    hyphenation: BTreeMap<ProofLang, Option<Arc<Patterns>>>,
    /// The estimated memory of the patterns in [`State::hyphenation`].
    hyphenation_bytes: u64,
    /// (locale, reason) of pack hyphenation files that failed to load.
    hyphenation_errors: Vec<(String, String)>,
    /// Counts changes, so a scan or load that started before one is not kept.
    changes: u64,
}

static STATE: RwLock<State> =
    RwLock::new(State { dir: None, scan: None, hyphenation: BTreeMap::new(), hyphenation_bytes: 0, hyphenation_errors: Vec::new(), changes: 0 });

fn read() -> RwLockReadGuard<'static, State> {
    STATE.read().unwrap_or_else(PoisonError::into_inner)
}

fn write() -> RwLockWriteGuard<'static, State> {
    STATE.write().unwrap_or_else(PoisonError::into_inner)
}

/// Use `dir` as the installed-packs folder (`<font-store folder>/language-packs`); `None`: no
/// packs. Every dictionary loads again and text is checked again
/// ([`crate::dictionary_generation`] changes), so call it again after a pack is installed or
/// removed (or call [`reload`]).
pub fn set_packs_dir(dir: Option<PathBuf>) {
    {
        let mut s = write();
        s.dir = dir;
        forget(&mut s);
    }
    crate::reload_dictionaries();
}

/// Read the packs folder again (a pack was installed or removed), as [`set_packs_dir`] with the
/// same folder.
pub fn reload() {
    forget(&mut write());
    crate::reload_dictionaries();
}

fn forget(s: &mut State) {
    s.scan = None;
    s.hyphenation.clear();
    s.hyphenation_bytes = 0;
    s.hyphenation_errors.clear();
    s.changes = s.changes.wrapping_add(1);
}

/// The installed-packs folder set with [`set_packs_dir`].
pub fn packs_dir() -> Option<PathBuf> {
    read().dir.clone()
}

/// The installed packs, by locale.
pub fn installed() -> Vec<InstalledPack> {
    scan().packs.iter().map(|(p, _)| p.clone()).collect()
}

/// Why each pack that couldn't be used was skipped or failed to load, as (locale or folder name,
/// reason): a missing or unreadable `pack.toml`, a path outside the pack, a hyphenation file that
/// isn't UTF-8 or is too large. A spelling dictionary that fails to load is reported by
/// [`crate::dictionary_load_error`] like any other.
pub fn load_errors() -> Vec<(String, String)> {
    let mut out = scan().errors.clone();
    out.extend(read().hyphenation_errors.iter().cloned());
    out
}

/// The licence texts of the Language data in use, as (title, full text): the English data
/// embedded at build time, then each installed pack's `LICENCES/` files (About › Language data).
pub fn licence_texts() -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    // One Moby entry: the embedded data's, else the copy built into the crate (`en-words.dic`).
    if crate::data::EN_US_DIC.is_empty() {
        out.push(("English word list (Moby Hyphenator II)".into(), BUILT_IN_MOBY_NOTICE.into()));
    } else {
        out.push(("English word list and hyphenation (Moby Hyphenator II)".into(), MOBY_NOTICE.into()));
    }
    out.push(("English word supplement (en-extra.txt)".into(), EXTRA_EN_NOTICE.into()));
    out.extend(crate::data::EMBEDDED_LICENCES.iter().map(|(t, x)| ((*t).to_string(), (*x).to_string())));
    // Each file is checked against what is left before it is read, so no more is ever read.
    let mut left: u64 = MAX_LICENCE_TOTAL;
    for (p, _) in &scan().packs {
        for (file, text) in licence_files(&p.path, &mut left) {
            out.push((format!("{} ({}): {}", p.name, p.locale, plain_text(&file)), text));
        }
        if left == 0 {
            log::warn!("Language pack licences: {MAX_LICENCE_TOTAL} bytes in all; the rest aren't shown");
            break;
        }
    }
    out
}

/// Most bytes of pack licence text [`licence_texts`] reads in all.
const MAX_LICENCE_TOTAL: u64 = 16 << 20;

/// The notice of the embedded Moby word list (craft-i18n `language-data/en-us/en-us.dic`).
const MOBY_NOTICE: &str = "The Moby Hyphenator II word list by Grady Ward (Project Gutenberg eBook #3204) is in the public domain. \
The English hyphenation patterns were trained from it for the Craft apps and are distributed with them under MIT OR Apache-2.0.";

/// The notice of the word list built into the crate (`data/en-words.dic`).
const BUILT_IN_MOBY_NOTICE: &str = "The English word list built into craft-proof is the Moby Hyphenator II word list by Grady Ward \
(Project Gutenberg eBook #3204), which is in the public domain.";

/// The notice of our English supplement (`data/en-extra.txt`, and craft-i18n's copy).
const EXTRA_EN_NOTICE: &str = "The English word supplement (en-extra.txt), common words the Moby list lacks, is written by \
WordCraft contributors and licensed MIT OR Apache-2.0.";

/// The locales whose upstream Language data is embedded in this build: `en-us`, and by default `de`,
/// `pl`, `pt`, `it` (until Language packs ship, CP4.4; our own `ru-extra.txt` is embedded but not
/// listed); a build with `CRAFT_PROOF_EMBED`
/// embeds English and the ones it names (`en`: English only).
pub fn embedded_locales() -> &'static [&'static str] {
    crate::data::EMBEDDED_LOCALES
}

/// The scan of the packs folder, made on first use after each change.
fn scan() -> Arc<Scan> {
    let (dir, changes) = {
        let s = read();
        if let Some(scan) = &s.scan {
            return scan.clone();
        }
        (s.dir.clone(), s.changes)
    };
    let found = Arc::new(dir.as_deref().map(scan_dir).unwrap_or_default());
    let mut s = write();
    if s.changes != changes {
        // The folder changed meanwhile: this scan serves this call only.
        return found;
    }
    s.scan.get_or_insert(found).clone()
}

/// Read every pack in `dir` (sorted by folder name, at most [`MAX_PACKS`]).
fn scan_dir(dir: &Path) -> Scan {
    let mut scan = Scan::default();
    let entries = match std::fs::read_dir(dir) {
        Ok(e) => e,
        Err(e) => {
            // No folder yet is no packs, not an error.
            if e.kind() != std::io::ErrorKind::NotFound {
                scan.errors.push((dir.display().to_string(), e.to_string()));
            }
            return scan;
        }
    };
    let mut names: Vec<String> = entries.filter_map(Result::ok).filter_map(|e| e.file_name().into_string().ok()).take(MAX_PACKS * 2).collect();
    names.sort();
    for name in names.into_iter().filter(|n| !n.starts_with('.')).take(MAX_PACKS) {
        match read_pack(&dir.join(&name), &name) {
            Ok(found) => scan.packs.push(found),
            Err(e) => {
                log::warn!("Language pack {name}: {e}");
                scan.errors.push((name, e));
            }
        }
    }
    scan
}

/// One pack folder, named `folder`.
fn read_pack(path: &Path, folder: &str) -> Result<(InstalledPack, Holds), String> {
    if !is_locale(folder) {
        return Err("the folder name isn't a lowercase language tag".into());
    }
    let meta = std::fs::symlink_metadata(path).map_err(|e| e.to_string())?;
    if !meta.is_dir() {
        return Err("not a folder".into());
    }
    let toml = path.join(PACK_TOML);
    if !is_regular_file(&toml) {
        return Err("no pack.toml".into());
    }
    let text = String::from_utf8(read_capped(&toml, MAX_PACK_TOML)?).map_err(|_| "pack.toml: not UTF-8".to_string())?;
    let info = parse_pack_toml(&text)?;
    if info.locale != folder {
        return Err(format!("pack.toml names locale {:?}, not {folder:?}", info.locale));
    }
    let holds = Holds {
        spelling: is_regular_file(&path.join(format!("{SPELLING}.aff"))) && is_regular_file(&path.join(format!("{SPELLING}.dic"))),
        hyphenation: is_regular_file(&path.join(HYPHENATION)) || is_regular_file(&path.join(NONSTANDARD)),
    };
    let name = info.name.unwrap_or_else(|| info.locale.clone());
    Ok((InstalledPack { locale: info.locale, name, licence: info.licence, path: path.to_path_buf() }, holds))
}

/// What `pack.toml` says.
struct PackInfo {
    locale: String,
    name: Option<String>,
    licence: String,
}

/// Parse `pack.toml`: `locale` and `licence` are required strings, `name` optional; anything else
/// is kept for people, but every value under a key that names a file (`path`, `file`, `files`,
/// or ending in `_path`, `_file`, `_files`), at any depth, must be a plain relative path inside
/// the pack.
fn parse_pack_toml(text: &str) -> Result<PackInfo, String> {
    let table: toml::Table = text.parse().map_err(|e: toml::de::Error| format!("pack.toml: {}", e.message()))?;
    check_paths(&toml::Value::Table(table.clone()), None, 0)?;
    let string = |key: &str| table.get(key).and_then(toml::Value::as_str).map(str::to_string);
    let locale = string("locale").ok_or("pack.toml: no locale")?;
    if !is_locale(&locale) {
        return Err(format!("pack.toml: {locale:?} isn't a lowercase language tag"));
    }
    let licence = string("licence").or_else(|| string("license")).map(|l| plain_text(&l)).filter(|l| !l.is_empty()).ok_or("pack.toml: no licence")?;
    let name = string("name").map(|n| plain_text(&n)).filter(|n| !n.is_empty());
    Ok(PackInfo { locale, name, licence })
}

/// Text from a pack shown to people (its name, licence and licence file names): without control, bidirectional or other format
/// characters (U+202E would reverse what follows), trimmed, at most 200 characters.
pub(crate) fn plain_text(s: &str) -> String {
    s.chars().filter(|&c| !c.is_control() && !is_format(c)).take(200).collect::<String>().trim().to_string()
}

/// Unicode format characters (general category Cf): bidirectional controls, zero-width ones,
/// the soft hyphen, tags.
fn is_format(c: char) -> bool {
    matches!(c,
        '\u{ad}' | '\u{600}'..='\u{605}' | '\u{61c}' | '\u{6dd}' | '\u{70f}' | '\u{890}'..='\u{891}' | '\u{8e2}' | '\u{180e}'
        | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2064}' | '\u{2066}'..='\u{206f}' | '\u{feff}'
        | '\u{fff9}'..='\u{fffb}' | '\u{110bd}' | '\u{110cd}' | '\u{13430}'..='\u{1343f}' | '\u{1bca0}'..='\u{1bca3}'
        | '\u{1d173}'..='\u{1d17a}' | '\u{e0001}' | '\u{e0020}'..='\u{e007f}')
}

/// Deepest nesting of tables and arrays checked in `pack.toml` (deeper is refused).
const MAX_TOML_DEPTH: usize = 16;

/// Every string under a key that names a file is a [`safe_relative`] path.
fn check_paths(v: &toml::Value, key: Option<&str>, depth: usize) -> Result<(), String> {
    if depth > MAX_TOML_DEPTH {
        return Err("pack.toml: nested too deeply".into());
    }
    let names_file = key.is_some_and(|k| {
        let k = k.to_ascii_lowercase();
        ["path", "file", "files"].contains(&k.as_str()) || k.ends_with("_path") || k.ends_with("_file") || k.ends_with("_files")
    });
    match v {
        toml::Value::String(s) if names_file && !safe_relative(s) => {
            Err(format!("pack.toml: {:?} = {s:?} points outside the pack", key.unwrap_or_default()))
        }
        toml::Value::Table(t) => t.iter().try_for_each(|(k, v)| check_paths(v, Some(k), depth + 1)),
        toml::Value::Array(a) => a.iter().try_for_each(|v| check_paths(v, key, depth + 1)),
        _ => Ok(()),
    }
}

/// A relative path that stays inside the folder it is read from: no root, drive, `..`, `.`,
/// backslash, empty part or control character.
fn safe_relative(p: &str) -> bool {
    !p.is_empty()
        && !p.contains('\\')
        && !p.contains(':')
        && !p.chars().any(char::is_control)
        && p.split('/').all(|part| !part.is_empty() && part != "." && part != "..")
}

/// A lowercase BCP 47 tag as packs are named: ASCII lowercase letters and digits in parts of 1 to
/// 8 joined by `-`, at most [`MAX_LOCALE`] characters.
fn is_locale(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= MAX_LOCALE
        && s.split('-').all(|p| !p.is_empty() && p.len() <= 8 && p.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit()))
}

/// A regular file, not a symbolic link (a pack never reads through one).
fn is_regular_file(p: &Path) -> bool {
    std::fs::symlink_metadata(p).is_ok_and(|m| m.is_file())
}

/// A pack file: a regular file (not a symbolic link) of at most `cap` bytes.
fn read_capped(p: &Path, cap: u64) -> Result<Vec<u8>, String> {
    use std::io::Read;
    if !is_regular_file(p) {
        return Err(format!("{}: not a regular file", p.display()));
    }
    let err = |e: std::io::Error| format!("{}: {e}", p.display());
    let f = std::fs::File::open(p).map_err(err)?;
    let mut buf = Vec::new();
    f.take(cap.saturating_add(1)).read_to_end(&mut buf).map_err(err)?;
    if buf.len() as u64 > cap {
        return Err(format!("{}: too large (over {cap} bytes)", p.display()));
    }
    Ok(buf)
}

/// The licence texts in a pack's `LICENCES/` folder, by file name.
fn licence_files(pack: &Path, left: &mut u64) -> Vec<(String, String)> {
    let dir = pack.join(LICENCES);
    if !std::fs::symlink_metadata(&dir).is_ok_and(|m| m.is_dir()) {
        return Vec::new();
    }
    let Ok(entries) = std::fs::read_dir(&dir) else { return Vec::new() };
    let mut names: Vec<String> = entries
        .filter_map(Result::ok)
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| !n.starts_with('.'))
        .take(MAX_LICENCE_FILES)
        .collect();
    names.sort();
    names
        .into_iter()
        .filter_map(|n| {
            let path = dir.join(&n);
            let size = std::fs::symlink_metadata(&path).ok().filter(std::fs::Metadata::is_file)?.len();
            if size > (*left).min(MAX_LICENCE) {
                // Too big, or over what is left: this file is skipped, smaller ones still fit.
                log::warn!("Language pack licence {} is {size} bytes; not shown", path.display());
                return None;
            }
            let bytes = read_capped(&path, size.min(MAX_LICENCE)).ok()?;
            *left = left.saturating_sub(bytes.len() as u64);
            Some((n, String::from_utf8_lossy(&bytes).into_owned()))
        })
        .collect()
}

/// Lowercase pack locales for Hunspell dictionary names: `pt_BR` gives `pt-br`, then `pt`.
fn locales_for(names: &[&str]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut primaries = Vec::new();
    let mut push = |l: String| {
        if is_locale(&l) && !out.contains(&l) {
            out.push(l);
        }
    };
    for n in names {
        let l = n.to_ascii_lowercase().replace('_', "-");
        // Keep the exact legacy name, and derive its fallbacks from the written form.
        let written_form = crate::lang::norwegian_pack_alias(&l);
        let parts: Vec<&str> = written_form.as_deref().unwrap_or(&l).split('-').collect();
        // A variant after the region (`ca-es-valencia`) is the language-and-variant pack's
        // (`ca-valencia`) before the region's or the language's alone.
        let without = crate::lang::region_index(&parts).filter(|r| r + 1 < parts.len()).map(|r| crate::lang::without_index(&parts, r).join("-"));
        // The primary alone must use the same script (`sr_Latn` cannot use Cyrillic `sr`).
        let primary = parts[0];
        if same_script(written_form.as_deref().unwrap_or(n), primary) {
            primaries.push(primary.to_string());
        }
        push(l);
        if let Some(regional) = written_form.filter(|tag| tag.contains('-')) {
            push(regional);
        }
        if let Some(w) = without {
            push(w);
        }
    }
    for primary in primaries {
        push(primary);
    }
    out
}

/// The locale that a pack, named in lowercase, stands for: the bare `es` pack is Spain's (`es-es`) and the
/// bare `de` pack Germany's (`de-de`), as their sources are; any other pack is its locale.
pub fn pack_region(locale: &str) -> &str {
    match locale {
        "es" => "es-es",
        "de" => "de-de",
        l => l,
    }
}

/// Are two tags written in the same script ([`crate::lang::effective_script`])?
fn same_script(a: &str, b: &str) -> bool {
    crate::lang::effective_script(a) == crate::lang::effective_script(b)
}

fn same_pack_language(a: &str, b: &str) -> bool {
    crate::lang::pack_written_primary(a) == crate::lang::pack_written_primary(b) && same_script(a, b)
}

/// `name` as packs are named: `pt_BR` gives `pt-br`.
fn pack_name(name: &str) -> String {
    name.to_ascii_lowercase().replace('_', "-")
}

/// The place of the pack `locale` among `locales`, best first, by the region it stands for.
fn named_place(locales: &[String], locale: &str) -> Option<usize> {
    let region = pack_region(locale);
    locales.iter().position(|l| l == region)
}

/// The place of the pack `locale` for `locales`: its own among them, else after all of them for
/// another region's pack of the same language (`pt` → `pt-br`). `None` for another language's or
/// another script's.
fn place(locales: &[String], locale: &str) -> Option<usize> {
    named_place(locales, locale).or_else(|| locales.iter().any(|l| same_pack_language(l, locale)).then_some(locales.len()))
}

/// The folders of the installed packs with hyphenation patterns for `locales`, best first
/// ([`place`], then by locale). Liturgical Latin and plain Latin never serve each other: their
/// hyphenation differs, and spelling still falls back from one to the other.
fn hyphenation_dirs(locales: &[String]) -> Vec<PathBuf> {
    let scan = scan();
    // Liturgical Latin is an edition, not a regional fallback for ordinary Latin.
    let liturgical = locales.iter().any(|l| l == crate::lang::LITURGICAL_LATIN);
    let mut out: Vec<(usize, &InstalledPack)> = scan
        .packs
        .iter()
        .filter(|(p, h)| h.hyphenation && (p.locale == crate::lang::LITURGICAL_LATIN) == liturgical)
        .filter_map(|(p, _)| Some((place(locales, &p.locale)?, p)))
        .collect();
    out.sort_by_key(|(place, _)| *place);
    out.into_iter().map(|(_, p)| p.path.clone()).collect()
}

/// The folders of the installed packs with a spelling dictionary for the Hunspell dictionary
/// `names` (`pt_BR`, `pt-BR`, `pt`), best first ([`crate::hunspell::find`] reads them), in two
/// tiers: the pack of the first name's own region ([`region_locales`]: `pt-br`), then every other
/// one (the other names' regions, then any other region of the language: `pt-pt`, `pt`).
/// The system's exact-region dictionaries are searched between the two, so another region's pack
/// never beats them.
pub(crate) fn spelling_dirs(names: &[&str]) -> (Vec<PathBuf>, Vec<PathBuf>) {
    if read().dir.is_none() {
        return (Vec::new(), Vec::new());
    }
    let (region, other): (Vec<_>, Vec<_>) = spelling_packs(&SpellingOrder::new(names)).into_iter().partition(|(rank, _)| rank.tier == Tier::Region);
    let folders = |packs: Vec<(Rank, PathBuf)>| packs.into_iter().map(|(_, path)| path).collect();
    (folders(region), folders(other))
}

/// The installed packs with a spelling dictionary that `order` reads, best first.
fn spelling_packs(order: &SpellingOrder) -> Vec<(Rank, PathBuf)> {
    let scan = scan();
    let mut out: Vec<(Rank, PathBuf)> =
        scan.packs.iter().filter(|(_, h)| h.spelling).filter_map(|(p, _)| Some((order.rank(&p.locale)?, p.path.clone()))).collect();
    // Stable: packs of one rank stay in the order of their locales.
    out.sort_by_key(|(rank, _)| *rank);
    out
}

/// Whether spelling reads a pack before or after the system's dictionaries of the text's region.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Tier {
    /// The text's own region: before them.
    Region,
    /// Any other pack: after them.
    Other,
}

/// Where spelling reads a pack for one language. The least is read first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Rank {
    tier: Tier,
    /// The pack's place among the locales looked for by name; their number for another region's.
    place: usize,
}

/// The order in which the spelling of one language reads Language packs, installed or not
/// ([`spelling_order`]). Packs are named by their locales (`pt-br`), in any letter case and with
/// `-` or `_`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpellingOrder {
    /// The pack locales looked for by name, best first.
    locales: Vec<String>,
    /// The text's own region ([`region_locales`]), as [`crate::lang::resource_locale`] writes it.
    region: Vec<String>,
    /// Only the packs looked for by name are read (English), never another region's.
    exact: bool,
}

impl SpellingOrder {
    /// The order for the Hunspell dictionary `names`, then the other packs of their languages.
    fn new(names: &[&str]) -> Self {
        let region = region_locales(names).iter().map(|locale| crate::lang::resource_locale(locale)).collect();
        SpellingOrder { locales: locales_for(names), region, exact: false }
    }

    /// The order for the Hunspell dictionary `names` and no other pack.
    fn exact(names: &[&str]) -> Self {
        SpellingOrder { locales: names.iter().map(|n| pack_name(n)).collect(), region: Vec::new(), exact: true }
    }

    /// `None` for a pack that never serves the language. `locale` is written as packs are named.
    fn rank(&self, locale: &str) -> Option<Rank> {
        let place = if self.exact { named_place(&self.locales, locale) } else { place(&self.locales, locale) }?;
        let in_region = self.region.contains(&crate::lang::resource_locale(pack_region(locale)));
        Some(Rank { tier: if in_region { Tier::Region } else { Tier::Other }, place })
    }

    /// Is the pack `a` read before the pack `b` when both are installed with a spelling
    /// dictionary? A pack that serves the language comes before one that does not. `false` for one
    /// pack compared with itself and for two that do not serve the language.
    pub fn reads_before(&self, a: &str, b: &str) -> bool {
        let key = |locale: &str| {
            let locale = pack_name(locale);
            let rank = self.rank(&locale).filter(|_| is_locale(&locale))?;
            Some((rank, locale))
        };
        match (key(a), key(b)) {
            (Some(a), Some(b)) => a < b,
            (a, _) => a.is_some(),
        }
    }

    /// Is the pack `locale` looked for by name, or only read as another region's pack of the
    /// language? For Spanish of Mexico, `es-419` is looked for by name and `es-ar` is not. The bare
    /// `es` and `de` packs are looked for as `es-es` and `de-de` ([`pack_region`]).
    pub fn looks_for(&self, locale: &str) -> bool {
        named_place(&self.locales, &pack_name(locale)).is_some()
    }
}

/// The order in which the spelling of `lang` reads Language packs. It reads no pack for
/// [`ProofLang::Other`], nor for an English whose dictionary is embedded in this build.
///
/// This is the order among packs only: the dictionaries folder comes before every pack, and the
/// system's dictionaries of the text's own region before another region's pack
/// ([`crate::hunspell::candidates`]). It does not depend on what is installed.
///
/// ```
/// use craft_proof::{ProofLang, packs::spelling_order};
///
/// let mexico = spelling_order(ProofLang::EsMx);
/// assert!(mexico.reads_before("es-mx", "es-419"));
/// assert!(!mexico.reads_before("es-ar", "es-419"));
/// ```
pub fn spelling_order(lang: ProofLang) -> SpellingOrder {
    if lang.is_english() {
        return SpellingOrder::exact(crate::english::pack_names(lang));
    }
    let names = crate::languages::spelling_names(lang);
    SpellingOrder::new(&names.iter().map(String::as_str).collect::<Vec<_>>())
}

/// The folders of the installed packs with a spelling dictionary whose locale is exactly one of
/// `names` (`en_GB` → `en-gb`), in that order: no other region, no language alone.
pub(crate) fn exact_spelling_dirs(names: &[&str]) -> Vec<PathBuf> {
    if read().dir.is_none() {
        return Vec::new();
    }
    spelling_packs(&SpellingOrder::exact(names)).into_iter().map(|(_, path)| path).collect()
}

/// The pack locales of `names`' own region: the first name's (`pt_BR` → `pt-br`, `es_ES` →
/// `es-es`, which the bare `es` pack is), and, when it names no region (`sr_Cyrl`), the language
/// alone (`sr`) if it is written in the same script. A region's language-alone pack (`fr` for
/// `fr_CA`) is another region's: it comes after the system's dictionary of the right region.
pub(crate) fn region_locales(names: &[&str]) -> Vec<String> {
    let Some(first) = names.first() else { return Vec::new() };
    let first = first.to_ascii_lowercase().replace('_', "-");
    let written_form = crate::lang::norwegian_pack_alias(&first);
    let locale = written_form.as_deref().unwrap_or(&first);
    let primary = locale.split('-').next().unwrap_or_default();
    let mut out = vec![first.clone()];
    if crate::lang::region(locale).is_none() && same_script(locale, primary) && first != primary {
        out.push(primary.to_string());
    }
    out.retain(|l| is_locale(l));
    out
}

/// The pack locales whose patterns hyphenate `lang`, best first; none for English (embedded)
/// and languages without proofing.
fn hyphenation_locales(lang: ProofLang) -> Vec<String> {
    let names: &[&str] = match lang {
        ProofLang::Pl => &["pl"],
        ProofLang::Bg => &["bg"],
        ProofLang::Pt => &["pt"],
        ProofLang::It => &["it"],
        ProofLang::Hr => &["hr"],
        ProofLang::Tr => &["tr"],
        ProofLang::Ru => &["ru"],
        ProofLang::Cs => &["cs"],
        ProofLang::Id => &["id"],
        ProofLang::Gu => &["gu-in", "gu"],
        ProofLang::Hi => &["hi-in", "hi"],
        ProofLang::Es => &["es-es", "es"],
        ProofLang::EsMx => &["es-mx", "es-419", "es"],
        ProofLang::Es419 => &["es-419", "es"],
        ProofLang::EsUy => &["es-uy", "es-419", "es"],
        ProofLang::De => &["de", "de-1996", "de-de"],
        ProofLang::Pack(l) => return crate::pack_lang::hyphenation_locales(l),
        ProofLang::En | ProofLang::EnGb | ProofLang::EnAu | ProofLang::EnCa | ProofLang::He | ProofLang::Other => &[],
    };
    names.iter().map(|n| (*n).to_string()).collect()
}

/// The hyphenation patterns of an installed pack for `lang`, if there is one (read on first use
/// after each change). A pack file that fails to load is reported by [`load_errors`] and the next
/// pack (or the embedded patterns) is used.
pub(crate) fn hyphenation(lang: ProofLang) -> Option<Arc<Patterns>> {
    let changes = {
        let s = read();
        if let Some(p) = s.hyphenation.get(&lang) {
            return p.clone();
        }
        if s.dir.is_none() && embedded(&hyphenation_locales(lang), |p| !p.patterns.is_empty() || !p.nonstandard.is_empty()).is_empty() {
            return None;
        }
        s.changes
    };
    let mut errors = Vec::new();
    let mut found = None;
    for dir in hyphenation_dirs(&hyphenation_locales(lang)) {
        if let Some(p) = patterns_from_directory(&dir, &mut errors) {
            found = Some(Arc::new(p));
            break;
        }
    }
    if found.is_none() {
        found = patterns_from_embedded(&embedded(&hyphenation_locales(lang), |p| !p.patterns.is_empty() || !p.nonstandard.is_empty()), &mut errors)
            .map(Arc::new);
    }
    let mut s = write();
    if s.changes == changes && !s.hyphenation.contains_key(&lang) {
        // ponytail: cleared when full, an LRU if many languages each need their patterns.
        let bytes = found.as_deref().map_or(0, pattern_bytes);
        remember_patterns(&mut s, lang, found.clone(), bytes, MAX_HYPHENATION_BYTES);
        for e in errors {
            if !s.hyphenation_errors.contains(&e) {
                s.hyphenation_errors.push(e);
            }
        }
    }
    found
}

/// Read installed optional replacement patterns, retaining standard fallback and diagnostics.
fn patterns_from_directory(dir: &Path, errors: &mut Vec<(String, String)>) -> Option<Patterns> {
    for name in [NONSTANDARD, HYPHENATION] {
        let path = dir.join(name);
        if !is_regular_file(&path) {
            continue;
        }
        match load_patterns(&path) {
            Ok(p) => return Some(p),
            Err(error) => {
                let locale = dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                log::warn!("Language pack {locale}: {error}");
                errors.push((locale, error));
            }
        }
    }
    None
}

/// Read embedded replacement patterns with the same fallback as installed packs.
fn patterns_from_embedded(packs: &[&EmbeddedPack], errors: &mut Vec<(String, String)>) -> Option<Patterns> {
    for pack in packs {
        for (name, text) in [(NONSTANDARD, pack.nonstandard), (HYPHENATION, pack.patterns)] {
            if text.is_empty() {
                continue;
            }
            let read = if name == NONSTANDARD { Patterns::from_huhyphn(text) } else { Ok(Patterns::parse(text)) };
            match read.and_then(|p| if p.is_empty() { Err("no patterns".into()) } else { Ok(p) }) {
                Ok(patterns) => return Some(patterns),
                Err(error) => {
                    let error = format!("{name}: {error}");
                    log::warn!("embedded Language pack {}: {error}", pack.locale);
                    errors.push((pack.locale.to_string(), error));
                }
            }
        }
    }
    None
}

/// Estimated memory of `p`.
fn pattern_bytes(p: &Patterns) -> u64 {
    (p.len() as u64).saturating_add(p.exception_count() as u64).saturating_mul(BYTES_PER_PATTERN).saturating_add(p.extra_memory())
}

/// Remember `lang`'s pack patterns (`bytes` of them): over [`MAX_HYPHENATION_LOOKUPS`] languages
/// or `budget` bytes, the ones remembered so far are forgotten first. Patterns larger than the
/// whole budget are still kept alone, or they would be read from disk for every word.
fn remember_patterns(s: &mut State, lang: ProofLang, found: Option<Arc<Patterns>>, bytes: u64, budget: u64) {
    if s.hyphenation.len() >= MAX_HYPHENATION_LOOKUPS || s.hyphenation_bytes.saturating_add(bytes) > budget {
        s.hyphenation.clear();
        s.hyphenation_bytes = 0;
    }
    s.hyphenation.insert(lang, found);
    s.hyphenation_bytes = s.hyphenation_bytes.saturating_add(bytes);
}

/// Read installed UTF-8 patterns (at most the dictionary cap): `hyphenation.nonstandard` with the
/// Libhyphen reader, `hyphenation.pat` as TeX or plain Liang patterns, as before, whatever its
/// first line says.
fn load_patterns(path: &Path) -> Result<Patterns, String> {
    let bytes = read_capped(path, crate::hunspell::MAX_FILE)?;
    let text = String::from_utf8(bytes).map_err(|_| format!("{}: not UTF-8", path.display()))?;
    let read = if path.file_name().is_some_and(|name| name == NONSTANDARD) { Patterns::from_huhyphn(&text) } else { Ok(Patterns::parse(&text)) };
    let p = read.map_err(|e| format!("{}: {e}", path.display()))?;
    if p.is_empty() {
        return Err(format!("{}: no patterns", path.display()));
    }
    Ok(p)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Regression: malformed embedded regional patterns fall back to generic.
    #[test]
    fn malformed_embedded_regional_patterns_fall_back_to_generic() {
        let packs = [
            EmbeddedPack { locale: "hu-hu", aff: b"", dic: b"", patterns: "", nonstandard: "UTF-8\nas5szony/sz=,0,1" },
            EmbeddedPack { locale: "hu", aff: b"", dic: b"", patterns: "", nonstandard: "UTF-8\nas5szon2y/sz=,2,1" },
        ];
        let names = vec!["hu-hu".to_string(), "hu".to_string()];
        let mut errors = Vec::new();
        let p = patterns_from_embedded(&embedded_in(&packs, &names, |p| !p.patterns.is_empty() || !p.nonstandard.is_empty()), &mut errors).unwrap();
        assert_eq!(p.opportunities(&"asszony".chars().collect::<Vec<_>>()).unwrap()[0].suffix.as_ref(), "z");
        assert_eq!(errors.len(), 1);
        assert!(errors[0].1.contains("line 2"));
    }
    /// Invalid optional records, including unsupported two-level input, retain the same-pack standard fallback.
    #[test]
    fn embedded_nonstandard_failure_keeps_standard_patterns() {
        for invalid in ["UTF-8\nas5szony/sz=,0,1", "UTF-8\na1b\nNEXTLEVEL\nc1d"] {
            let packs = [EmbeddedPack { locale: "hu", aff: b"", dic: b"", patterns: "a1b", nonstandard: invalid }];
            let mut errors = Vec::new();
            let p = patterns_from_embedded(&[&packs[0]], &mut errors).unwrap();
            assert_eq!(p.points(&['a', 'b']).unwrap(), vec![1]);
            assert_eq!(errors.len(), 1);
            assert!(errors[0].1.starts_with("hyphenation.nonstandard:"));
        }
    }
    /// Rejected installed two-level files retain the standard fallback, with or without a header.
    #[test]
    fn installed_two_level_patterns_keep_standard_fallback() {
        let dir = std::env::temp_dir().join(format!("craft-proof-nextlevel-fallback-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(HYPHENATION), "ba1na").unwrap();
        for input in ["UTF-8\na1b\nNEXTLEVEL\nc1d\n", "a1b\nNEXTLEVEL\nc1d\n"] {
            std::fs::write(dir.join(NONSTANDARD), input).unwrap();
            let mut errors = Vec::new();
            let patterns = patterns_from_directory(&dir, &mut errors).unwrap();
            assert_eq!(patterns.points(&"banana".chars().collect::<Vec<_>>()), Some(vec![2]), "{input}");
            assert_eq!(errors.len(), 1);
            assert!(errors[0].1.contains(NONSTANDARD) && errors[0].1.contains("NEXTLEVEL"), "{errors:?}");
        }
        std::fs::remove_dir_all(dir).unwrap();
    }
    /// Regression: embedded fallback skips locales without the requested resource.
    #[test]
    fn embedded_fallback_skips_locales_without_the_requested_resource() {
        let packs = [
            EmbeddedPack { locale: "hu-hu", aff: b"aff", dic: b"dic", patterns: "", nonstandard: "" },
            EmbeddedPack { locale: "hu", aff: b"", dic: b"", patterns: "a1b", nonstandard: "" },
        ];
        let names = vec!["hu_HU".to_string(), "hu".to_string()];
        assert_eq!(embedded_in(&packs, &names, |p| !p.patterns.is_empty() || !p.nonstandard.is_empty()).first().unwrap().locale, "hu");
        assert_eq!(embedded_in(&packs, &names, |p| !p.aff.is_empty() && !p.dic.is_empty()).first().unwrap().locale, "hu-hu");
        let packs = [
            EmbeddedPack { locale: "hu-hu", aff: b"", dic: b"", patterns: "a1b", nonstandard: "" },
            EmbeddedPack { locale: "hu", aff: b"aff", dic: b"dic", patterns: "", nonstandard: "" },
        ];
        assert_eq!(embedded_in(&packs, &names, |p| !p.aff.is_empty() && !p.dic.is_empty()).first().unwrap().locale, "hu");
    }
    /// Embedded packs are reported as Language data even when no built-in files are present.
    #[test]
    fn embedded_packs_do_not_have_the_no_data_contract() {
        for pack in crate::data::PACKS {
            assert!(embedded_locales().contains(&pack.locale), "{} is embedded Language data", pack.locale);
        }
    }
    /// Regression: broken nonstandard file retains regular patterns and the error.
    #[test]
    fn broken_nonstandard_file_retains_regular_patterns_and_the_error() {
        let dir = std::env::temp_dir().join(format!("craft-proof-pattern-fallback-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(NONSTANDARD), "UTF-8\nas5szony/sz=,0,1\n").unwrap();
        std::fs::write(dir.join(HYPHENATION), "ba1na").unwrap();
        let mut errors = Vec::new();
        let p = patterns_from_directory(&dir, &mut errors).unwrap();
        assert_eq!(p.points(&"banana".chars().collect::<Vec<_>>()).unwrap(), vec![2]);
        assert_eq!(errors.len(), 1);
        assert!(errors[0].1.contains("line 2"));
        std::fs::remove_file(dir.join(HYPHENATION)).unwrap();
        errors.clear();
        assert!(patterns_from_directory(&dir, &mut errors).is_none());
        assert_eq!(errors.len(), 1);
        assert!(errors[0].1.contains("line 2"));
        assert!(!errors[0].1.contains("not a regular file"));
        std::fs::remove_file(dir.join(NONSTANDARD)).unwrap();
        std::fs::write(dir.join(HYPHENATION), "ba1na").unwrap();
        errors.clear();
        assert!(patterns_from_directory(&dir, &mut errors).is_some());
        assert!(errors.is_empty());
        std::fs::remove_dir_all(&dir).unwrap();
    }
    /// Regression: malformed pack patterns keep their line number.
    #[test]
    fn malformed_pack_patterns_keep_their_line_number() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(NONSTANDARD);
        std::fs::write(&path, "UTF-8\nas5szony/sz=,0,1\n").unwrap();
        let error = load_patterns(&path).unwrap_err();
        assert!(error.contains("line 2"), "{error}");
        assert!(error.contains("invalid start"), "{error}");
    }

    /// A legacy pack whose `hyphenation.pat` starts with a `UTF-8` line keeps the TeX reader,
    /// installed or embedded; only an explicit `hyphenation.nonstandard` brings replacement rules.
    /// Both pattern files are invented for this test.
    #[test]
    fn legacy_utf8_pattern_packs_keep_tex_reading_and_nonstandard_stays_explicit() {
        const LEGACY: &str = "UTF-8\n% written before nonstandard patterns\nba1na 1na\n\\hyphenation{\nna-na\n}\n";
        const INVENTED_NONSTANDARD: &str = "UTF-8\n% invented test records\n1ka\nas5sza/sz=,2,1\n";
        let banana: Vec<char> = "banana".chars().collect();
        let kassza: Vec<char> = "kassza".chars().collect();
        let read_as_tex = |p: &Patterns| {
            assert!(!p.has_nonstandard());
            assert_eq!(p.points(&banana), Some(vec![2, 4]));
            assert_eq!(p.exception("nana"), Some(&[2][..]));
        };
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(HYPHENATION), LEGACY).unwrap();
        let mut errors = Vec::new();
        read_as_tex(&patterns_from_directory(dir.path(), &mut errors).unwrap());
        let embedded = EmbeddedPack { locale: "hu", aff: b"", dic: b"", patterns: LEGACY, nonstandard: "" };
        read_as_tex(&patterns_from_embedded(&[&embedded], &mut errors).unwrap());
        assert!(errors.is_empty(), "{errors:?}");

        let expected = Some(vec![crate::patterns::Opportunity { at: 3, suffix: "z".into() }]);
        std::fs::write(dir.path().join(NONSTANDARD), INVENTED_NONSTANDARD).unwrap();
        assert_eq!(patterns_from_directory(dir.path(), &mut errors).unwrap().opportunities(&kassza), expected);
        let embedded = EmbeddedPack { nonstandard: INVENTED_NONSTANDARD, ..embedded };
        assert_eq!(patterns_from_embedded(&[&embedded], &mut errors).unwrap().opportunities(&kassza), expected);
        assert!(errors.is_empty(), "{errors:?}");
    }

    /// #5208 review: until Language packs are published, the default build embeds the
    /// carry-over locales (de, pl, pt, it patterns, ru-extra); `CRAFT_PROOF_EMBED=en` is the
    /// English-only build (CP4.4's default once language-packs-1 is pinned).
    #[test]
    fn the_default_build_embeds_the_carry_over_locales() {
        let embed = option_env!("CRAFT_PROOF_EMBED").unwrap_or_default().to_ascii_lowercase();
        let mut named: Vec<_> = embed.split(',').map(str::trim).filter(|locale| !locale.is_empty()).collect();
        let uses_defaults = named.is_empty();
        if uses_defaults {
            named.extend(["de", "pl", "pt", "it", "ru"]);
        }
        for l in embedded_locales() {
            assert!(
                l.starts_with("en-")
                    || *l == "ru"
                    || named.iter().any(|e| e == l || *e == "all")
                    || crate::data::PACKS.iter().any(|p| p.locale == *l),
                "{l} is embedded"
            );
        }
        if cfg!(craft_proof_data) && uses_defaults {
            for l in ["de", "pl", "pt", "it"] {
                assert!(embedded_locales().contains(&l), "{l} is embedded by default");
            }
        }
    }

    #[test]
    fn pack_toml_paths_stay_inside_the_pack() {
        let ok = "locale = \"nl\"\nlicence = \"BSD-3-Clause\"\nname = \"Nederlands\"\nsources = [\"https://example.org/nl.aff\"]\n[[file]]\npath = \"LICENCES/COPYING\"\n";
        let info = parse_pack_toml(ok).unwrap();
        assert_eq!((info.locale.as_str(), info.name.as_deref(), info.licence.as_str()), ("nl", Some("Nederlands"), "BSD-3-Clause"));
        for bad in ["../../etc/passwd", "/etc/passwd", "C:/x", "LICENCES/../../x", "a\\b", "", "./x"] {
            let t = format!("locale = \"nl\"\nlicence = \"MIT\"\n[[file]]\npath = {bad:?}\n");
            assert!(parse_pack_toml(&t).is_err(), "{bad:?}");
            let t = format!("locale = \"nl\"\nlicence = \"MIT\"\nlicence_files = [{bad:?}]\n");
            assert!(parse_pack_toml(&t).is_err(), "{bad:?}");
        }
        for bad in [
            "licence = \"MIT\"\n",
            "locale = \"nl\"\n",
            "locale = \"../nl\"\nlicence = \"MIT\"\n",
            "locale = \"nl\"\nlicence = \"MIT\"\nlocale = \"x\"",
            "\u{0}",
        ] {
            assert!(parse_pack_toml(bad).is_err(), "{bad:?}");
        }
        let deep = format!("locale = \"nl\"\nlicence = \"MIT\"\nx = {}{}\n", "[".repeat(40), "]".repeat(40));
        assert!(parse_pack_toml(&deep).is_err());
    }
}
