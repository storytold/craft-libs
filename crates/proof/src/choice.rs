//! Which installed dictionary serves a language: every candidate ([`dictionary_candidates`]) and
//! the user's choice among them ([`prefer_dictionary`]). Without a choice each language uses the
//! first candidate that reads, as it always has.

use crate::ProofLang;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{PoisonError, RwLock};

/// What a dictionary is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[non_exhaustive]
pub enum DictionaryKind {
    /// Spelling: a Hunspell `.aff`/`.dic` pair, or built-in word lists.
    Spelling,
    /// Hyphenation: a `hyph_<locale>.dic` file, a Language pack's patterns, or built-in patterns
    /// and rules.
    Hyphenation,
}

/// Where a dictionary was found.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum DictionarySource {
    /// A dictionaries folder ([`crate::set_dictionaries_folder`] and the app's own).
    Folder,
    /// An installed Language pack ([`crate::packs`]).
    Pack,
    /// The system's or another app's folders (Hunspell, LibreOffice).
    System,
    /// Data built into the app: embedded dictionaries, patterns and rules.
    BuiltIn,
}

/// A dictionary that can serve a language.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Candidate {
    /// What [`prefer_dictionary`] takes: the file's path (a pack's folder for its hyphenation),
    /// or [`BUILT_IN`].
    pub id: String,
    /// What it is for.
    pub kind: DictionaryKind,
    /// Where it was found.
    pub source: DictionarySource,
    /// Its name: the file's stem (`de_CH`, `hyph_de_CH`), a pack's folder name, or what the
    /// built-in data is.
    pub name: String,
    /// The file (a pack's folder for its hyphenation); `None` for built-in data.
    pub file: Option<PathBuf>,
}

/// The [`Candidate::id`] of the built-in data.
pub const BUILT_IN: &str = "built-in";

/// A language's chosen dictionary.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Preference {
    /// This file (a spelling `.dic`, or a hyphenation dictionary in a dictionaries folder).
    File(PathBuf),
    /// This Language pack's hyphenation; folder files are skipped.
    Pack(PathBuf),
    /// The built-in data; files and installed packs are skipped.
    BuiltIn,
}

/// The chosen dictionaries, by kind and key: for spelling the language's first Hunspell name
/// (what [`crate::hunspell::find`] is asked with), for hyphenation the language's tag with its
/// region for the Englishes and Spanish varieties.
static PREFERENCES: RwLock<BTreeMap<(DictionaryKind, String), (String, Preference)>> = RwLock::new(BTreeMap::new());

fn preference(kind: DictionaryKind, key: &str) -> Option<(String, Preference)> {
    PREFERENCES.read().unwrap_or_else(PoisonError::into_inner).get(&(kind, key.to_string())).cloned()
}

/// The chosen spelling dictionary of the language that looks for the Hunspell `names`.
pub(crate) fn spelling_preference(names: &[&str]) -> Option<Preference> {
    let key = names.first()?;
    if PREFERENCES.read().unwrap_or_else(PoisonError::into_inner).is_empty() {
        return None;
    }
    preference(DictionaryKind::Spelling, key).map(|(_, p)| p)
}

/// The chosen hyphenation of `lang`.
pub(crate) fn hyphenation_preference(lang: ProofLang) -> Option<Preference> {
    if PREFERENCES.read().unwrap_or_else(PoisonError::into_inner).is_empty() {
        return None;
    }
    preference(DictionaryKind::Hyphenation, &crate::user_dict::list_tag(lang)).map(|(_, p)| p)
}

/// The Hunspell names `lang`'s spelling looks for, best first.
fn spelling_names(lang: ProofLang) -> Vec<String> {
    let names: Vec<&str> = if lang.is_english() {
        crate::english::own_names(lang).to_vec()
    } else if let Some(l) = lang.spelling_locale() {
        return crate::pack_lang::names(l);
    } else {
        crate::language(lang).map(|l| l.slot.names().to_vec()).unwrap_or_default()
    };
    names.into_iter().map(str::to_string).collect()
}

fn key(kind: DictionaryKind, lang: ProofLang) -> Option<String> {
    match kind {
        DictionaryKind::Spelling => spelling_names(lang).into_iter().next(),
        DictionaryKind::Hyphenation => Some(crate::user_dict::list_tag(lang).into_owned()).filter(|t| !t.is_empty()),
    }
}

fn stem(p: &Path) -> String {
    p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
}

/// Where the file `dic` was found: a dictionaries folder first (it may lie inside the packs
/// folder), then a Language pack, else the system.
fn source_of(dic: &Path, folders: &[PathBuf]) -> DictionarySource {
    if dic.parent().is_some_and(|p| folders.iter().any(|f| f == p)) {
        DictionarySource::Folder
    } else if crate::packs::packs_dir().is_some_and(|d| dic.starts_with(d)) {
        DictionarySource::Pack
    } else {
        DictionarySource::System
    }
}

fn file_candidate(kind: DictionaryKind, file: PathBuf, folders: &[PathBuf]) -> Candidate {
    let source = source_of(&file, folders);
    candidate(kind, file, source)
}

fn candidate(kind: DictionaryKind, file: PathBuf, source: DictionarySource) -> Candidate {
    let name = match source {
        DictionarySource::Pack => file.parent().map(stem_of_dir).unwrap_or_default(),
        _ => stem(&file),
    };
    Candidate { id: file.display().to_string(), kind, source, name, file: Some(file) }
}

fn stem_of_dir(d: &Path) -> String {
    d.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

fn built_in(kind: DictionaryKind, name: &str) -> Candidate {
    Candidate { id: BUILT_IN.to_string(), kind, source: DictionarySource::BuiltIn, name: name.to_string(), file: None }
}

/// Every installed spelling and hyphenation dictionary that can serve `lang`, from the
/// dictionaries folders, installed Language packs, the system and the built-in data, spelling
/// first, each kind in the order the automatic choice tries them. English hyphenation is always
/// the built-in data. Looks in the folders now; reads no dictionary.
pub fn dictionary_candidates(lang: ProofLang) -> Vec<Candidate> {
    let folders = crate::hunspell::user_dirs();
    let mut out = spelling_candidates(lang, &folders);
    out.extend(hyphenation_candidates(lang));
    out
}

fn spelling_candidates(lang: ProofLang, folders: &[PathBuf]) -> Vec<Candidate> {
    let kind = DictionaryKind::Spelling;
    let names = spelling_names(lang);
    let refs: Vec<&str> = names.iter().map(String::as_str).collect();
    let mut out: Vec<Candidate> = Vec::new();
    if lang.is_english() {
        let in_folders = crate::hunspell::user_candidates(&refs);
        // Australian English's British fallback is among them, as in the automatic choice.
        let elsewhere: Vec<Candidate> = crate::english::exact_candidates(lang, crate::hunspell::candidates_exact)
            .into_iter()
            .filter(|(_, dic)| !in_folders.iter().any(|(_, d)| d == dic))
            .map(|(_, dic)| file_candidate(kind, dic, folders))
            .collect();
        out.extend(in_folders.into_iter().map(|(_, dic)| file_candidate(kind, dic, folders)));
        // With SCOWL built in, it comes before the system's dictionaries; else the word list
        // built into the crate comes after them.
        if crate::scowl::dict(lang).is_some() {
            out.push(built_in(kind, "SCOWL"));
            out.extend(elsewhere);
        } else {
            out.extend(elsewhere);
            out.push(built_in(kind, "word list"));
        }
        return out;
    }
    if refs.is_empty() {
        return out;
    }
    out.extend(crate::hunspell::candidates(&refs).into_iter().map(|(_, dic)| file_candidate(kind, dic, folders)));
    if let Some(pack) = crate::packs::embedded_spelling_in(crate::data::PACKS, &refs).first() {
        out.push(built_in(kind, pack.locale));
    }
    out
}

fn hyphenation_candidates(lang: ProofLang) -> Vec<Candidate> {
    let kind = DictionaryKind::Hyphenation;
    if lang.is_english() {
        return vec![built_in(kind, "English")];
    }
    let mut out: Vec<Candidate> =
        crate::hyphen::hyphenation_files_for(lang).into_iter().map(|f| candidate(kind, f, DictionarySource::Folder)).collect();
    out.extend(crate::packs::hyphenation_dirs(lang).into_iter().map(|dir| Candidate {
        id: dir.display().to_string(),
        kind,
        source: DictionarySource::Pack,
        name: stem_of_dir(&dir),
        file: Some(dir),
    }));
    let built = lang.built_in();
    let has_built_in = crate::packs::has_embedded_hyphenation(lang)
        || matches!(built, ProofLang::Pl | ProofLang::Pt | ProofLang::It | ProofLang::De | ProofLang::Bg | ProofLang::Tr | ProofLang::Ru)
        || crate::indic::Script::of(built).is_some();
    if has_built_in {
        out.push(built_in(kind, &lang.tag()));
    }
    out
}

/// Use the candidate `id` ([`dictionary_candidates`]) for `lang`'s `kind` from now on; `None`
/// (the default) goes back to the automatic choice. A chosen file that can't be read falls back
/// to the automatic choice. Dictionaries load again and text is checked again
/// ([`crate::dictionary_generation`] changes).
///
/// # Errors
/// `id` isn't a candidate of that kind for `lang`.
pub fn prefer_dictionary(lang: ProofLang, kind: DictionaryKind, id: Option<&str>) -> Result<(), String> {
    let Some(key) = key(kind, lang) else {
        return match id {
            None => Ok(()),
            Some(id) => Err(format!("{id} isn't a dictionary for {}", lang.tag())),
        };
    };
    let chosen = match id {
        None => None,
        Some(id) => {
            let Some(c) = dictionary_candidates(lang).into_iter().find(|c| c.kind == kind && c.id == id) else {
                return Err(format!("{id} isn't a dictionary for {}", lang.tag()));
            };
            let preference = match (c.source, c.file) {
                (DictionarySource::BuiltIn, _) | (_, None) => Preference::BuiltIn,
                (DictionarySource::Pack, Some(dir)) if kind == DictionaryKind::Hyphenation => Preference::Pack(dir),
                (_, Some(file)) => Preference::File(file),
            };
            Some((c.id, preference))
        }
    };
    {
        let mut prefs = PREFERENCES.write().unwrap_or_else(PoisonError::into_inner);
        match chosen {
            Some(c) => prefs.insert((kind, key), c),
            None => prefs.remove(&(kind, key)),
        };
    }
    match kind {
        DictionaryKind::Spelling => crate::reload_dictionaries(),
        DictionaryKind::Hyphenation => {
            // Pack patterns first: a folder lookup that reads the generation after the bump below
            // must see the cleared pack cache, or it could keep a folder file the pack replaces.
            crate::packs::forget_hyphenation();
            crate::hyphen::forget_hyphenation_choices();
            crate::DICTIONARY_GENERATION.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
    }
    Ok(())
}

/// The candidate id chosen for `lang`'s `kind` ([`prefer_dictionary`]); `None`: the automatic
/// choice.
pub fn preferred_dictionary(lang: ProofLang, kind: DictionaryKind) -> Option<String> {
    preference(kind, &key(kind, lang)?).map(|(id, _)| id)
}
