//! Hyphenation dictionaries in the dictionaries folders ([`crate::hunspell::user_dirs`]):
//! `hyph_<locale>.dic` files in the libhyphen format ([`Patterns::from_libhyphen`]), read on
//! first use and again after the folder changes ([`crate::set_dictionaries_folder`]). A file
//! serves the languages whose Hunspell names its locale matches (`hyph_de_CH.dic`: `de-CH`).
//! English keeps its bundled hyphenation.

use super::{Patterns, ProofLang};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, PoisonError, RwLock, RwLockWriteGuard};

/// A hyphenation dictionary found in a dictionaries folder.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct InstalledHyphenation {
    /// The file.
    pub file: PathBuf,
    /// The locale its name gives, as a lower-case tag (`hyph_de_CH.dic`: `de-ch`).
    pub locale: String,
    /// Why it can't be read, if it can't.
    pub error: Option<String>,
}

/// Most `hyph_*.dic` files looked at, over every folder.
const MAX_FILES: usize = 1024;
/// Most files kept read at once (cleared when full).
const MAX_LOADED: usize = 32;
/// Most languages whose choice is kept (cleared when full).
const MAX_LANGUAGES: usize = 256;

type Loaded = Result<Arc<Patterns>, String>;

struct State {
    /// Bumped by every reload and preference change, so a choice computed before one isn't kept.
    generation: u64,
    /// The files found, each with its locale, in folder order.
    files: Option<Vec<(PathBuf, String)>>,
    loaded: BTreeMap<PathBuf, Loaded>,
    /// Each language's file, once looked up (`None`: no file serves it).
    chosen: BTreeMap<ProofLang, Option<(PathBuf, Arc<Patterns>)>>,
}

static STATE: RwLock<State> = RwLock::new(State { generation: 0, files: None, loaded: BTreeMap::new(), chosen: BTreeMap::new() });

fn write() -> RwLockWriteGuard<'static, State> {
    STATE.write().unwrap_or_else(PoisonError::into_inner)
}

/// Forget the files found and read (the dictionaries folder changed).
pub(crate) fn reload() {
    let mut s = write();
    s.generation = s.generation.wrapping_add(1);
    s.files = None;
    s.loaded.clear();
    s.chosen.clear();
}

/// Forget which file serves each language and the files read (a preference changed).
pub(crate) fn forget_choices() {
    let mut s = write();
    s.generation = s.generation.wrapping_add(1);
    s.loaded.clear();
    s.chosen.clear();
}

/// The lower-case locale tag in a hyphenation dictionary's file name: `hyph_de_CH.dic` gives
/// `de-ch`; `None` for any other name.
pub(crate) fn locale_of(name: &str) -> Option<String> {
    let tag = name.strip_prefix("hyph_")?.strip_suffix(".dic")?.replace('_', "-").to_ascii_lowercase();
    tag.split('-').all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_alphanumeric())).then_some(tag)
}

fn scan() -> Vec<(PathBuf, String)> {
    let mut out: Vec<(PathBuf, String)> = Vec::new();
    for dir in crate::hunspell::user_dirs() {
        let Ok(entries) = std::fs::read_dir(&dir) else { continue };
        let mut names: Vec<String> = entries.filter_map(Result::ok).filter_map(|e| e.file_name().into_string().ok()).take(MAX_FILES * 4).collect();
        names.sort();
        for name in names {
            let Some(locale) = locale_of(&name) else { continue };
            let file = dir.join(&name);
            if !file.is_file() {
                continue;
            }
            out.push((file, locale));
            if out.len() >= MAX_FILES {
                return out;
            }
        }
    }
    out
}

fn files(s: &mut State) -> Vec<(PathBuf, String)> {
    s.files.get_or_insert_with(scan).clone()
}

fn load(s: &mut State, file: &Path) -> Loaded {
    if let Some(loaded) = s.loaded.get(file) {
        return loaded.clone();
    }
    let loaded = crate::hunspell::read_capped(file)
        .and_then(|bytes| Patterns::from_libhyphen(&bytes).map_err(|e| format!("{}: {e}", file.display())))
        .map(Arc::new);
    if let Err(e) = &loaded {
        log::warn!("hyphenation dictionary {e}");
    }
    if s.loaded.len() >= MAX_LOADED {
        s.loaded.clear();
    }
    s.loaded.insert(file.to_path_buf(), loaded.clone());
    loaded
}

/// The Hunspell names whose `hyph_<name>.dic` serves `lang`, as lower-case tags, best first;
/// none for English and for text in no language.
pub(crate) fn locales_for(lang: ProofLang) -> Vec<String> {
    if lang.is_english() {
        return Vec::new();
    }
    let names: Vec<String> = match lang.spelling_locale() {
        Some(l) => crate::pack_lang::names(l),
        None => crate::language(lang).map(|l| l.slot.names().iter().map(|n| (*n).to_string()).collect()).unwrap_or_default(),
    };
    let mut out: Vec<String> = Vec::new();
    for n in names {
        let tag = n.replace('_', "-").to_ascii_lowercase();
        if !out.contains(&tag) {
            out.push(tag);
        }
    }
    out
}

/// The files that could serve `lang`, best first: by locale (`sv-se`, then `sv`), each
/// locale's in folder order.
pub(crate) fn files_for(lang: ProofLang) -> Vec<PathBuf> {
    let files = files(&mut write());
    locales_for(lang).iter().flat_map(|tag| files.iter().filter(move |(_, l)| l == tag).map(|(f, _)| f.clone())).collect()
}

/// The file serving `lang` and its patterns: the preferred one ([`crate::prefer_dictionary`]),
/// else (also when the preferred one can't be read) the first that reads; `None` when none does,
/// when the built-in data is preferred, or when a Language pack is preferred and a pack's
/// patterns load.
pub(crate) fn chosen(lang: ProofLang) -> Option<(PathBuf, Arc<Patterns>)> {
    let generation = {
        let s = STATE.read().unwrap_or_else(PoisonError::into_inner);
        if let Some(c) = s.chosen.get(&lang) {
            return c.clone();
        }
        s.generation
    };
    let preference = crate::choice::hyphenation_preference(lang);
    let pack_serves = matches!(preference, Some(crate::choice::Preference::Pack(_))) && crate::packs::hyphenation(lang).is_some();
    let candidates = files_for(lang);
    let mut s = write();
    let found = match preference {
        Some(crate::choice::Preference::BuiltIn) => None,
        _ if pack_serves => None,
        Some(crate::choice::Preference::File(file)) if candidates.contains(&file) => {
            let preferred = load(&mut s, &file).ok().map(|p| (file, p));
            preferred.or_else(|| candidates.into_iter().find_map(|f| load(&mut s, &f).ok().map(|p| (f, p))))
        }
        _ => candidates.into_iter().find_map(|f| load(&mut s, &f).ok().map(|p| (f, p))),
    };
    if s.generation != generation {
        return found;
    }
    if s.chosen.len() >= MAX_LANGUAGES {
        s.chosen.clear();
    }
    s.chosen.insert(lang, found.clone());
    found
}

/// Every hyphenation dictionary in the dictionaries folders, with why it can't be read if it
/// can't (each is read to find out).
pub fn installed_hyphenation() -> Vec<InstalledHyphenation> {
    let mut s = write();
    files(&mut s).into_iter().map(|(file, locale)| InstalledHyphenation { error: load(&mut s, &file).err(), file, locale }).collect()
}

/// The hyphenation dictionary in a dictionaries folder that hyphenates `lang` now, if one does.
pub fn hyphenation_file(lang: ProofLang) -> Option<PathBuf> {
    chosen(lang).map(|(file, _)| file)
}
