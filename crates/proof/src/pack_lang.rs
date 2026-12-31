//! Proofing for any language by its locale ([`crate::ProofLang::Pack`]): its Hunspell dictionary (the
//! dictionaries folder, then an installed Language pack, then the system's), read by the shared
//! affix engine. Most use default suggestion tuning and no grammar rules; French locales add
//! the spelling tuning and conservative typography in [`crate::fr`] without a separate cache.
//!
//! The loaded dictionaries share a memory budget ([`MAX_LOADED_BYTES`], estimated from their
//! files); the one used least recently goes first, but never one used during the current
//! [`in_one_check`] call, so a paragraph in many languages loads each dictionary once. Locales
//! with no dictionary are remembered apart and take no room.
//!
//! A word none of whose letters is in a script the dictionary's words are written in (a Cyrillic
//! word in a Dutch run) isn't this language's: it is never marked, as Word leaves a word in another
//! script alone. A word in the dictionary's script is always checked, whatever its letters.

use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, PoisonError, RwLock};

use crate::affix::AffixDict;
use crate::affix_suggest::Tuning;
use crate::lang::PackLocale;

/// The memory budget of the loaded dictionaries, in estimated bytes.
pub(crate) const MAX_LOADED_BYTES: u64 = 256 << 20;
/// Estimated memory per byte of `.aff` and `.dic` file.
const BYTES_PER_FILE_BYTE: u64 = 6;
/// Most locales remembered as having no dictionary (the oldest is forgotten first when full).
const MAX_MISSING: usize = 256;

/// The budget in force (tests lower it).
static BUDGET: AtomicU64 = AtomicU64::new(MAX_LOADED_BYTES);
/// Dictionaries loaded from disk so far (tests count them).
static LOADS: AtomicU64 = AtomicU64::new(0);

thread_local! {
    /// The clock when this thread's current [`in_one_check`] call started.
    static CHECK_FROM: Cell<Option<u64>> = const { Cell::new(None) };
}

struct Loaded {
    locale: PackLocale,
    dict: Arc<AffixDict>,
    /// The scripts its words are written in ([`scripts`]), sorted.
    scripts: Arc<[u32]>,
    /// The `.dic` it came from.
    file: Option<PathBuf>,
    /// Estimated memory.
    bytes: u64,
    used: u64,
}

struct Cache {
    loaded: Vec<Loaded>,
    /// Locales with no dictionary (or one that failed to load).
    missing: Vec<PackLocale>,
    clock: u64,
    /// Counts reloads, so a load that started before one is not kept.
    reloads: u64,
}

static CACHE: RwLock<Cache> = RwLock::new(Cache { loaded: Vec::new(), missing: Vec::new(), clock: 0, reloads: 0 });

/// Forget every loaded dictionary (the dictionaries folder or the packs changed).
pub(crate) fn reload() {
    let mut c = CACHE.write().unwrap_or_else(PoisonError::into_inner);
    c.loaded.clear();
    c.missing.clear();
    c.reloads = c.reloads.wrapping_add(1);
}

/// Run `f` as one check (a paragraph): no dictionary it uses is evicted before it returns, even
/// over the budget.
pub(crate) fn in_one_check<R>(f: impl FnOnce() -> R) -> R {
    let outer = CHECK_FROM.with(Cell::get);
    let _end = outer.is_none().then(|| {
        let now = CACHE.read().unwrap_or_else(PoisonError::into_inner).clock;
        CHECK_FROM.with(|c| c.set(Some(now.wrapping_add(1))));
        EndCheck
    });
    f()
}

/// Ends the outermost [`in_one_check`] when dropped: also when `f` panics (`Session::run` catches
/// it), or every dictionary would stay pinned on this thread and the budget never hold again.
struct EndCheck;

impl Drop for EndCheck {
    fn drop(&mut self) {
        CHECK_FROM.with(|c| c.set(None));
    }
}

/// Remember that `locale` has no dictionary; when [`MAX_MISSING`] are remembered, the oldest is
/// forgotten (clearing them all would look every other one up again).
fn remember_missing(missing: &mut Vec<PackLocale>, locale: PackLocale) {
    if missing.len() >= MAX_MISSING {
        missing.remove(0);
    }
    missing.push(locale);
}

/// The script of the letter `c`, as a number: the main alphabetic scripts by their Unicode blocks
/// (Latin with its extensions, Greek, Cyrillic, Armenian, Hebrew, Arabic, Georgian, Hangul, kana,
/// Han, Ethiopic); any other letter by its 128-character block. Only told apart, never named.
fn script_of(c: char) -> u32 {
    const SCRIPTS: &[(u32, u32, u32)] = &[
        (0x0041, 0x024F, 1),
        (0x0250, 0x02AF, 1),
        (0x1E00, 0x1EFF, 1),
        (0x2C60, 0x2C7F, 1),
        (0xA720, 0xA7FF, 1),
        (0xAB30, 0xAB6F, 1),
        (0xFF21, 0xFF5A, 1),
        (0x0370, 0x03FF, 2),
        (0x1F00, 0x1FFF, 2),
        (0x0400, 0x052F, 3),
        (0x1C80, 0x1C8F, 3),
        (0x2DE0, 0x2DFF, 3),
        (0xA640, 0xA69F, 3),
        (0x0530, 0x058F, 4),
        (0xFB13, 0xFB17, 4),
        (0x0590, 0x05FF, 5),
        (0xFB1D, 0xFB4F, 5),
        (0x0600, 0x06FF, 6),
        (0x0750, 0x077F, 6),
        (0x08A0, 0x08FF, 6),
        (0xFB50, 0xFDFF, 6),
        (0xFE70, 0xFEFF, 6),
        (0x10A0, 0x10FF, 7),
        (0x1C90, 0x1CBF, 7),
        (0x2D00, 0x2D2F, 7),
        (0x1100, 0x11FF, 8),
        (0x3130, 0x318F, 8),
        (0xAC00, 0xD7AF, 8),
        (0x3040, 0x30FF, 9),
        (0x3400, 0x4DBF, 10),
        (0x4E00, 0x9FFF, 10),
        (0x1200, 0x139F, 11),
    ];
    let u = u32::from(c);
    SCRIPTS.iter().find(|(lo, hi, _)| (*lo..=*hi).contains(&u)).map_or(0x100 + (u >> 7), |(_, _, s)| *s)
}

/// The scripts the words of `d` are written in ([`script_of`] of their letters), sorted.
fn scripts(d: &AffixDict) -> Arc<[u32]> {
    let mut seen = std::collections::BTreeSet::new();
    for c in d.stems().flat_map(str::chars).filter(|c| c.is_alphabetic()) {
        seen.insert(script_of(c));
    }
    seen.into_iter().collect()
}

/// Is `word` in another script than the dictionary's (`scripts`): none of its letters is in one
/// of them? A word in the dictionary's script is never, whatever its letters (`zzzz` in Dutch).
fn other_script(word: &str, scripts: &[u32]) -> bool {
    !scripts.is_empty() && !word.chars().filter(|c| c.is_alphabetic()).any(|c| scripts.binary_search(&script_of(c)).is_ok())
}

#[cfg(test)]
pub(crate) fn loads() -> u64 {
    LOADS.load(Ordering::Relaxed)
}

#[cfg(test)]
pub(crate) fn set_budget(bytes: u64) {
    BUDGET.store(bytes, Ordering::Relaxed);
}

/// Hunspell file names for `locale`, best first: `fr-fr` → `fr_FR`, `fr-FR`, `fr`;
/// `sr-latn` → `sr_Latn`, `sr-Latn` (never plain `sr`, which is Cyrillic); `sr-cyrl-rs` →
/// `sr_Cyrl_RS`, `sr-Cyrl-RS`, `sr_Cyrl`, `sr-Cyrl`, `sr_RS`, `sr-RS`, `sr` (Cyrillic is Serbian's
/// default script, [`crate::lang::default_script`]); `sr` → `sr`, `sr_Cyrl`, `sr-Cyrl`.
pub(crate) fn names(locale: PackLocale) -> Vec<String> {
    let parts: Vec<&str> = locale.as_str().split('-').collect();
    let script = parts.iter().position(|p| crate::lang::is_script(p));
    let cased: Vec<String> = parts
        .iter()
        .enumerate()
        .map(|(i, p)| {
            if i == 0 {
                (*p).to_string()
            } else if Some(i) == script {
                let mut c = p.chars();
                c.next().map(|f| f.to_ascii_uppercase().to_string() + c.as_str()).unwrap_or_default()
            } else if p.len() == 2 {
                p.to_ascii_uppercase()
            } else {
                (*p).to_string()
            }
        })
        .collect();
    let mut out: Vec<String> = Vec::new();
    let mut push = |parts: &[String]| {
        for sep in ["_", "-"] {
            let n = parts.join(sep);
            if !out.contains(&n) {
                out.push(n);
            }
        }
    };
    let primary = locale.primary();
    let default = crate::lang::default_script(primary);
    // Each shorter prefix too (`sr-latn-rs` → `sr-latn`), never dropping the script subtag.
    let keep = script.map_or(1, |s| s + 1);
    // The region subtag, when one follows the language (and script): a variant after it
    // (`ca-ES-valencia`) is also looked up without it (`ca-valencia`), before the region alone,
    // as packs and dictionaries name a variant by the language and the variant.
    let region = crate::lang::region_index(&parts);
    for n in (keep..=cased.len()).rev() {
        let prefix = cased.get(..n).unwrap_or_default();
        push(prefix);
        if let Some(r) = region
            && r + 1 < n
        {
            push(&crate::lang::without_index(prefix, r));
        }
    }
    match script {
        // The language's default script: its script-less names are in that script too.
        Some(s) if parts.get(s).is_some_and(|p| Some(*p) == default) => {
            let without = crate::lang::without_index(&cased, s);
            let region = crate::lang::region_index(&without);
            for n in (1..=without.len()).rev() {
                let prefix = without.get(..n).unwrap_or_default();
                push(prefix);
                if let Some(r) = region
                    && r + 1 < n
                {
                    push(&crate::lang::without_index(prefix, r));
                }
            }
        }
        Some(_) => {}
        // No script named: the language's default one may be spelled out (`sr-Cyrl`).
        None => {
            if let Some(d) = default {
                let mut c = d.chars();
                let d = c.next().map(|f| f.to_ascii_uppercase().to_string() + c.as_str()).unwrap_or_default();
                push(&[primary.to_string(), d]);
            }
        }
    }
    out
}

/// Look up each canonical name then its legacy forms, before falling back to a less specific locale.
pub(crate) fn names_with_aliases(locale: PackLocale) -> Vec<String> {
    let canonical = names(locale);
    let primary = locale.primary();
    let legacy_primaries = crate::lang::legacy_pack_primaries(primary);
    if legacy_primaries.is_empty() {
        return canonical;
    }
    let mut out = Vec::new();
    let dash = |byte| if byte == b'_' { b'-' } else { byte };
    for group in canonical.chunk_by(|a, b| a.bytes().map(dash).eq(b.bytes().map(dash))) {
        out.extend(group.iter().cloned());
        for name in group {
            let suffix = name.strip_prefix(primary).unwrap_or_default();
            out.extend(legacy_primaries.iter().map(|legacy| format!("{legacy}{suffix}")));
        }
        if matches!(primary, "nb" | "nn") {
            let tag = group[0].replace('_', "-");
            let suffix = tag.strip_prefix(primary).unwrap_or_default();
            for &(legacy, written_form) in crate::lang::NORWEGIAN_PACK_PREFIX_ALIASES {
                if written_form == primary {
                    let alias = format!("{legacy}{suffix}");
                    let lowercase = alias.to_ascii_lowercase();
                    for name in [alias.replace('-', "_"), alias, lowercase] {
                        if !out.contains(&name) {
                            out.push(name);
                        }
                    }
                }
            }
            for &(legacy, written_form) in crate::lang::NORWEGIAN_PACK_TAG_ALIASES {
                if tag.eq_ignore_ascii_case(written_form) {
                    for alias in [legacy.replace('-', "_"), legacy.to_string()] {
                        if !out.contains(&alias) {
                            out.push(alias);
                        }
                    }
                }
            }
        }
    }
    out
}

/// `locale`'s dictionary, loaded on first use; an empty one when there is none.
fn get(locale: PackLocale) -> (Arc<AffixDict>, Option<PathBuf>) {
    let (d, file, _) = get_with_scripts(locale);
    (d, file)
}

/// [`get`], with the dictionary's [`scripts`].
fn get_with_scripts(locale: PackLocale) -> (Arc<AffixDict>, Option<PathBuf>, Arc<[u32]>) {
    let reloads = {
        let mut c = CACHE.write().unwrap_or_else(PoisonError::into_inner);
        c.clock = c.clock.wrapping_add(1);
        let now = c.clock;
        if let Some(l) = c.loaded.iter_mut().find(|l| l.locale == locale) {
            l.used = now;
            return (l.dict.clone(), l.file.clone(), l.scripts.clone());
        }
        if c.missing.contains(&locale) {
            return (Arc::default(), None, Arc::from([]));
        }
        c.reloads
    };
    let (dict, file, bytes) = load(locale);
    let scripts = scripts(&dict);
    let mut c = CACHE.write().unwrap_or_else(PoisonError::into_inner);
    if c.reloads != reloads || c.loaded.iter().any(|l| l.locale == locale) || c.missing.contains(&locale) {
        return (dict, file, scripts);
    }
    if dict.is_empty() {
        remember_missing(&mut c.missing, locale);
        return (dict, file, scripts);
    }
    LOADS.fetch_add(1, Ordering::Relaxed);
    let budget = BUDGET.load(Ordering::Relaxed);
    let pinned_from = CHECK_FROM.with(Cell::get).unwrap_or(u64::MAX);
    let mut total: u64 = c.loaded.iter().map(|l| l.bytes).sum();
    while total.saturating_add(bytes) > budget {
        // The least recently used dictionary not used during this check.
        let Some(oldest) = c.loaded.iter().enumerate().filter(|(_, l)| l.used < pinned_from).min_by_key(|(_, l)| l.used).map(|(i, _)| i) else {
            break;
        };
        let gone = c.loaded.swap_remove(oldest);
        total = total.saturating_sub(gone.bytes);
    }
    let used = c.clock;
    c.loaded.push(Loaded { locale, dict: dict.clone(), scripts: scripts.clone(), file: file.clone(), bytes, used });
    (dict, file, scripts)
}

/// Load `locale`'s dictionary, with its estimated memory.
fn load(locale: PackLocale) -> (Arc<AffixDict>, Option<PathBuf>, u64) {
    let names = names_with_aliases(locale);
    let refs: Vec<&str> = names.iter().map(String::as_str).collect();
    load_candidates(locale, &names, crate::hunspell::candidates(&refs), crate::data::PACKS)
}

fn load_candidates(
    locale: PackLocale,
    names: &[String],
    candidates: Vec<(PathBuf, PathBuf)>,
    embedded: &[crate::packs::EmbeddedPack],
) -> (Arc<AffixDict>, Option<PathBuf>, u64) {
    let key = names.first().map_or("", String::as_str);
    let mut candidates = candidates.into_iter();
    let Some((aff, dic)) = candidates.next() else {
        return embedded_dictionary(embedded, names, key).unwrap_or_else(|| (Arc::default(), None, 0));
    };
    let has_aliases = !crate::lang::legacy_pack_primaries(locale.primary()).is_empty();
    let first = crate::hunspell::load(&aff, &dic)
        .and_then(|dict| if has_aliases && dict.is_empty() { Err("dictionary contains no words".into()) } else { Ok(dict) });
    let (aff, dic, dict) = match first {
        Ok(dict) => (aff, dic, dict),
        Err(error) => {
            // Keep trying candidates in priority order when this locale has legacy names.
            let fallback = if has_aliases {
                candidates.find_map(|(aff, dic)| {
                    let dict = crate::hunspell::load(&aff, &dic).ok().filter(|dict| !dict.is_empty())?;
                    Some((aff, dic, dict))
                })
            } else {
                None
            };
            let Some(found) = fallback else {
                if has_aliases && let Some(found) = embedded_dictionary(embedded, names, key) {
                    return found;
                }
                log::warn!("{locale} spelling: {error}");
                let _ = crate::hunspell::note_load::<()>(key, &dic, Err(error));
                return (Arc::default(), None, 0);
            };
            found
        }
    };
    let _ = crate::hunspell::note_load(key, &dic, Ok(()));
    let size = |p: &Path| std::fs::metadata(p).map_or(0, |m| m.len());
    let bytes = size(&aff).saturating_add(size(&dic)).saturating_mul(BYTES_PER_FILE_BYTE).max(1);
    (Arc::new(dict), Some(dic), bytes)
}

/// Select an embedded dictionary with the same regional fallback as installed packs.
fn embedded_dictionary(table: &[crate::packs::EmbeddedPack], names: &[String], key: &str) -> Option<(Arc<AffixDict>, Option<PathBuf>, u64)> {
    let refs: Vec<&str> = names.iter().map(String::as_str).collect();
    let packs = crate::packs::embedded_spelling_in(table, &refs);
    if packs.is_empty() {
        crate::hunspell::clear_load_error(key);
    }
    for pack in packs {
        let read = crate::hunspell::decode(pack.aff, pack.dic)
            .and_then(|(a, d)| AffixDict::from_hunspell(&a, &d, &[]))
            .and_then(|dictionary| if dictionary.is_empty() { Err("dictionary contains no words".into()) } else { Ok(dictionary) });
        let source = PathBuf::from(format!("<embedded Language pack {}>", pack.locale));
        match crate::hunspell::note_load(key, &source, read) {
            Ok(d) => {
                return Some((Arc::new(d), None, (pack.aff.len() as u64).saturating_add(pack.dic.len() as u64).saturating_mul(BYTES_PER_FILE_BYTE)));
            }
            Err(e) => log::warn!("{} spelling: {e}", pack.locale),
        }
    }
    None
}

/// Is a dictionary for `locale` available (its spelling is checked)?
pub(crate) fn has_dictionary(locale: PackLocale) -> bool {
    !get(locale).0.is_empty()
}

/// The `.dic` file `locale`'s spelling is read from now.
pub(crate) fn dictionary_file(locale: PackLocale) -> Option<PathBuf> {
    let (d, file) = get(locale);
    file.filter(|_| !d.is_empty())
}

/// Why `locale`'s dictionary failed to load, if it did.
pub(crate) fn load_error(locale: PackLocale) -> Option<String> {
    crate::hunspell::load_error(names(locale).first()?).map(|(_, e)| e)
}

/// Is `word` right in `locale`? Every word is when there is no dictionary.
pub(crate) fn is_correct(word: &str, locale: PackLocale, opts: &crate::Options) -> bool {
    let (d, _, scripts) = get_with_scripts(locale);
    if d.is_empty() {
        return true;
    }
    let Some(w) = crate::spelling::word_to_check_in(&d, word, opts) else { return true };
    if other_script(w, &scripts) {
        return true;
    }
    if locale.primary() == "fr" {
        return crate::fr::check(&d, w, opts);
    }
    check_word(&d, word, w, locale.primary())
}

/// The hyphenated part of a Dutch elision such as `'s-Hertogenbosch`.
pub(crate) fn dutch_elision(word: &str) -> bool {
    matches!(word.as_bytes(), [b's' | b'S' | b't' | b'T', b'-', ..])
}

fn check_word(d: &AffixDict, original: &str, word: &str, language: &str) -> bool {
    let known = |w: &str| d.check(w) || crate::in_user_dictionary(&w.to_lowercase());
    let dutch = language == "nl" && dutch_elision(word);
    let known_elision = || known(&format!("’{word}")) || known(&format!("'{word}"));
    if dutch {
        if original.starts_with('’') {
            return known_elision();
        }
        if original.starts_with('\'') && known_elision() {
            return true;
        }
    }
    if known(word) {
        return true;
    }
    // A user entry with a straight quote (`'t-proffiel`) may have been added from a quoted word,
    // so it also accepts the bare word.
    if dutch && crate::in_user_dictionary(&format!("'{word}").to_lowercase()) {
        return true;
    }
    if matches!(language, "ca" | "nl") && d.explicitly_forbidden(word) {
        return false;
    }
    if dutch && !original.starts_with('\'') && known_elision() {
        return false;
    }
    word.contains('-') && word.split('-').all(|part| part.chars().count() <= 1 || known(part))
}

/// Is `word` directly accepted by `locale`'s dictionary (or the user dictionary), without option
/// exemptions (`ignore_numbers`, `ignore_uppercase`) or hyphen-part fallback splitting?
pub(crate) fn is_known_word(word: &str, locale: PackLocale) -> bool {
    let (d, _, scripts) = get_with_scripts(locale);
    if d.is_empty() || word.chars().take(2).count() < 2 || !word.chars().any(char::is_alphabetic) || other_script(word, &scripts) {
        return false;
    }
    d.check(word) || crate::in_user_dictionary(&word.to_lowercase())
}

/// Check whether `locale`'s Hunspell dictionary decomposes `word` as a compound with a boundary at
/// byte offset `split_byte`.
pub(crate) fn compound_boundary(word: &str, split_byte: usize, locale: PackLocale) -> crate::affix::CompoundBoundary {
    let (d, _, scripts) = get_with_scripts(locale);
    if d.is_empty() || other_script(word, &scripts) {
        return crate::affix::CompoundBoundary::NotCompound;
    }
    d.compound_boundary(word, split_byte)
}

/// Suggestions for `word` in `locale`, best first, at most `max`.
pub(crate) fn suggest(word: &str, max: usize, locale: PackLocale) -> Vec<String> {
    let (d, _) = get(locale);
    if d.is_empty() {
        return Vec::new();
    }
    match locale.primary() {
        "fr" => crate::fr::suggest_in(&d, word, max),
        "nl" => dutch_suggestions(&d, word, max),
        _ => crate::affix_suggest::suggest_in(&d, word, max, &Tuning::DEFAULT),
    }
}

fn dutch_suggestions(d: &AffixDict, word: &str, max: usize) -> Vec<String> {
    let apostrophe = word.chars().next().filter(|c| matches!(c, '\'' | '’'));
    let body = word.trim_start_matches(['\'', '’']);
    if !dutch_elision(body) || max == 0 || body.len() > crate::affix::MAX_WORD_BYTES {
        return crate::affix_suggest::suggest_in(d, word, max, &Tuning::DEFAULT);
    }
    let mut full_forms = [format!("'{body}"), format!("’{body}")];
    if apostrophe == Some('’') {
        full_forms.swap(0, 1);
    }
    let mut found = Vec::new();
    if apostrophe.is_none() {
        found = crate::affix_suggest::suggest_in(d, word, max, &Tuning::DEFAULT);
        if let Some(full) = full_forms.iter().find(|full| d.can_suggest(full)) {
            let displayed = d.output(full).into_owned();
            if displayed != word {
                found.retain(|suggestion| suggestion != &displayed);
                found.insert(0, displayed);
                found.truncate(max);
            }
        }
    }
    for full in &full_forms {
        for mut suggestion in crate::affix_suggest::suggest_in(d, full, max - found.len(), &Tuning::DEFAULT) {
            if let Some(apostrophe) = apostrophe {
                if let Some(suffix) = suggestion.strip_prefix(['\'', '’']) {
                    suggestion = format!("{apostrophe}{suffix}");
                } else if apostrophe == '\'' {
                    suggestion.insert(0, apostrophe);
                }
            }
            if suggestion != word && !found.contains(&suggestion) {
                found.push(suggestion);
            }
        }
    }
    if let Some(apostrophe) = apostrophe {
        // A straight quote can enclose an ordinary word. A curly apostrophe stays only
        // when the restored elision is eligible as a dictionary suggestion.
        for bare in crate::affix_suggest::suggest_in(d, body, max - found.len(), &Tuning::DEFAULT) {
            let suffix = bare.strip_prefix(['\'', '’']).unwrap_or(&bare);
            let restored = format!("{apostrophe}{suffix}");
            let suggestion = if apostrophe == '\'' || d.can_suggest(&restored) || d.can_suggest(&format!("'{suffix}")) { restored } else { bare };
            if suggestion != word && !found.contains(&suggestion) {
                found.push(suggestion);
            }
        }
    }
    found
}

/// The pack locales whose hyphenation patterns serve a [`crate::ProofLang::Pack`] language: the locale,
/// then each shorter prefix not past a script subtag (`fr-ca` → `fr`).
pub(crate) fn hyphenation_locales(locale: PackLocale) -> Vec<String> {
    if locale.as_str() == crate::lang::LITURGICAL_LATIN {
        return vec![locale.as_str().to_string()];
    }
    let mut names: Vec<_> = names_with_aliases(locale).into_iter().filter(|n| !n.contains('_')).map(|n| n.to_ascii_lowercase()).collect();
    names.dedup();
    names
}

#[cfg(test)]
mod tests {
    use super::*;

    fn l(t: &str) -> PackLocale {
        PackLocale::new(t).unwrap()
    }

    #[test]
    fn spelling_keeps_catalan_forbidden_compounds_and_dutch_apostrophes() {
        let ca = AffixDict::from_hunspell("SET UTF-8\nFORBIDDENWORD Z\n", "3\ncol·legi\nhome\nhome-home/Z\n", &[]).unwrap();
        assert!(check_word(&ca, "col·legi", "col·legi", "ca"));
        for word in ["home-home", "Home-home", "HOME-HOME"] {
            assert!(!check_word(&ca, word, word, "ca"), "{word}");
        }

        let nl = AffixDict::from_hunspell("SET UTF-8\nTRY acdefghijklmnopqrstuvwxyz\nREP 1\nREP bosh bosch\n", "1\n's-Hertogenbosch\n", &[]).unwrap();
        assert!(check_word(&nl, "’s-Hertogenbosch", "s-Hertogenbosch", "nl"));
        assert!(!check_word(&nl, "’s-Hertogenbosh", "s-Hertogenbosh", "nl"));
        assert!(!check_word(&nl, "s-Hertogenbosch", "s-Hertogenbosch", "nl"));
        assert!(dutch_suggestions(&nl, "’s-Hertogenbosh", 5).contains(&"’s-Hertogenbosch".into()));
        assert!(dutch_suggestions(&nl, "s-Hertogenbosch", 5).contains(&"'s-Hertogenbosch".into()));
        let nl =
            AffixDict::from_hunspell("SET UTF-8\nFORBIDDENWORD Z\nREP 1\nREP 't-shrit t-shirt\n", "3\nt-shirt\n't-shirt/Z\nprofiel\n", &[]).unwrap();
        assert!(check_word(&nl, "t-shirt", "t-shirt", "nl"));
        assert!(!check_word(&nl, "’t-shirt", "t-shirt", "nl"));
        assert!(check_word(&nl, "T-profiel", "T-profiel", "nl"));
        assert!(check_word(&nl, "'T-profiel", "T-profiel", "nl"));
        assert!(check_word(&nl, "'t-shirt", "t-shirt", "nl"));

        assert!(dutch_suggestions(&nl, "t-shrit", 5).contains(&"t-shirt".into()));
        let quoted = dutch_suggestions(&nl, "'t-shrit", 5);
        assert!(quoted.contains(&"'t-shirt".into()));
        assert!(quoted.iter().all(|word| word.starts_with('\'')));
        assert!(dutch_suggestions(&nl, "’t-shrit", 5).contains(&"t-shirt".into()));
    }

    #[test]
    fn a_straight_quoted_user_entry_does_not_reject_the_bare_dutch_word() {
        let d = AffixDict::from_hunspell("SET UTF-8\n", "1\nprofiel\n", &[]).unwrap();
        assert!(!check_word(&d, "t-zqproffiel", "t-zqproffiel", "nl"));
        crate::add_word("'t-zqproffiel");
        assert!(check_word(&d, "'T-zqproffiel", "T-zqproffiel", "nl"));
        assert!(check_word(&d, "t-zqproffiel", "t-zqproffiel", "nl"));
        crate::remove_word("'t-zqproffiel");
    }

    #[test]
    fn dutch_spelling_accepts_dictionary_entries_with_curly_apostrophes() {
        let d = AffixDict::from_hunspell("SET UTF-8\n", "2\n’s-Hertogenbosch\nHertogenbosch\n", &[]).unwrap();
        assert!(check_word(&d, "’s-Hertogenbosch", "s-Hertogenbosch", "nl"));
        assert!(check_word(&d, "'s-Hertogenbosch", "s-Hertogenbosch", "nl"));
        assert!(!check_word(&d, "s-Hertogenbosch", "s-Hertogenbosch", "nl"));
        assert_eq!(dutch_suggestions(&d, "s-Hertogenbosch", 1), ["’s-Hertogenbosch"]);
    }

    #[test]
    fn dutch_suggestions_correct_the_body_of_a_curly_elision() {
        let d = AffixDict::from_hunspell("SET UTF-8\n", "1\nt-shirt\n", &[]).unwrap();
        assert_eq!(dutch_suggestions(&d, "’t-shrit", 1), ["t-shirt"]);
        assert!(!check_word(&d, "’t-shirt", "t-shirt", "nl"));

        let d = AffixDict::from_hunspell("SET UTF-8\n", "2\nt-shirt\n’t-shirt\n", &[]).unwrap();
        assert_eq!(dutch_suggestions(&d, "’t-shrit", 1), ["’t-shirt"]);
        assert!(check_word(&d, "’t-shirt", "t-shirt", "nl"));
    }

    #[test]
    fn dutch_elision_suggestions_respect_dictionary_output_conversion() {
        let d = AffixDict::from_hunspell("SET UTF-8\nOCONV 1\nOCONV ' ’\n", "1\n's-Hertogenbosch\n", &[]).unwrap();
        assert_eq!(dutch_suggestions(&d, "s-Hertogenbosch", 1), ["’s-Hertogenbosch"]);
    }

    /// An embedded word list can be loaded without affix rules.
    #[test]
    fn embedded_spelling_accepts_a_word_list_with_empty_affixes() {
        crate::hold_dictionary_tests();
        let packs = [
            crate::packs::EmbeddedPack { locale: "hu-hu", aff: b"SET UTF-8\n", dic: b"", patterns: "", nonstandard: "" },
            crate::packs::EmbeddedPack { locale: "hu", aff: b"", dic: b"1\nplainword\n", patterns: "", nonstandard: "" },
        ];
        let (dictionary, _, _) = embedded_dictionary(&packs, &names(l("hu-HU")), "test-embedded-empty-affixes").unwrap();
        assert!(dictionary.check("plainword") && !dictionary.check("wrongword"));
    }

    /// A generic language request can use a spelling pack for another region.
    #[test]
    fn generic_embedded_spelling_tries_a_different_region() {
        crate::hold_dictionary_tests();
        let packs = [
            crate::packs::EmbeddedPack { locale: "ro-ro", aff: b"", dic: b"1\nwronglanguage\n", patterns: "", nonstandard: "" },
            crate::packs::EmbeddedPack { locale: "hu-sk", aff: b"", dic: b"1\nregionalword\n", patterns: "", nonstandard: "" },
        ];
        let (dictionary, _, _) = embedded_dictionary(&packs, &names(l("hu")), "test-same-language-regional").unwrap();
        assert!(dictionary.check("regionalword") && !dictionary.check("wronglanguage"));
    }

    /// Regression: malformed embedded regional spelling falls back to generic.
    #[test]
    fn malformed_embedded_regional_spelling_falls_back_to_generic() {
        crate::hold_dictionary_tests();
        let packs = [
            crate::packs::EmbeddedPack { locale: "hu-hu", aff: b"SET UTF-8\n\xff", dic: b"1\nword\n", patterns: "", nonstandard: "" },
            crate::packs::EmbeddedPack { locale: "hu", aff: b"SET UTF-8\n", dic: b"1\nword\n", patterns: "", nonstandard: "" },
        ];
        let (dictionary, _, _) = embedded_dictionary(&packs, &names(l("hu-HU")), "test-embedded-fallback").unwrap();
        assert!(dictionary.check("word"));
    }
    /// A wordless regional dictionary falls back without suppressing spelling or suggestions.
    #[test]
    fn empty_embedded_regional_spelling_tries_the_generic_pack() {
        crate::hold_dictionary_tests();
        let packs = [
            crate::packs::EmbeddedPack { locale: "hu-hu", aff: b"SET UTF-8\n", dic: b"0\n", patterns: "", nonstandard: "" },
            crate::packs::EmbeddedPack { locale: "hu", aff: b"SET UTF-8\n", dic: b"1\nword\n", patterns: "", nonstandard: "" },
        ];
        let key = "test-empty-regional-fallback";
        let names = names(l("hu-HU"));
        assert!(embedded_dictionary(&packs[..1], &names, key).is_none());
        assert!(crate::hunspell::load_error(key).unwrap().1.contains("no words"));
        let (dictionary, file, bytes) = embedded_dictionary(&packs, &names, key).unwrap();
        assert!(dictionary.check("word") && !dictionary.check("wrongword"));
        assert!(file.is_none());
        assert_eq!(bytes, ((packs[1].aff.len() + packs[1].dic.len()) as u64) * BYTES_PER_FILE_BYTE);
        assert!(crate::hunspell::load_error(key).is_none());
    }

    /// Review follow-up (craft-libs#485): a panic inside a check (caught by the app) doesn't leave
    /// this thread's dictionaries pinned past the budget for good.
    #[test]
    fn a_panic_inside_a_check_ends_it() {
        let caught = std::panic::catch_unwind(|| in_one_check(|| panic!("a bug inside a check")));
        assert!(caught.is_err());
        assert_eq!(CHECK_FROM.with(Cell::get), None);
        in_one_check(|| {
            assert!(CHECK_FROM.with(Cell::get).is_some());
            in_one_check(|| ());
            assert!(CHECK_FROM.with(Cell::get).is_some(), "an inner check doesn't end the outer one");
        });
        assert_eq!(CHECK_FROM.with(Cell::get), None);
    }

    #[test]
    fn locales_and_file_names() {
        assert_eq!(l("nl-NL").as_str(), "nl-nl");
        assert_eq!(l("fr_FR.UTF-8").as_str(), "fr-fr");
        assert_eq!(l("ca-ES-valencia").as_str(), "ca-es-valencia");
        assert_eq!(l("sr-Latn-RS-x-private").as_str(), "sr-latn-rs");
        assert_eq!(l("zh-Hant-TW-somethinglong").as_str(), "zh-hant-tw");
        for bad in ["x-none", "i-klingon", "und", "zxx", "mul", "e", "-", "", "1x", "näh"] {
            assert_eq!(PackLocale::new(bad), None, "{bad}");
        }
        assert_eq!(names(l("nl")), ["nl"]);
        assert_eq!(names(l("fr-FR")), ["fr_FR", "fr-FR", "fr"]);
        assert_eq!(names(l("sr-Latn")), ["sr_Latn", "sr-Latn"]);
        assert_eq!(names(l("sr-Latn-RS")), ["sr_Latn_RS", "sr-Latn-RS", "sr_Latn", "sr-Latn"]);
        assert_eq!(names(l("sr-Cyrl-RS")), ["sr_Cyrl_RS", "sr-Cyrl-RS", "sr_Cyrl", "sr-Cyrl", "sr_RS", "sr-RS", "sr"]);
        assert_eq!(names(l("bs-Latn-BA")), ["bs_Latn_BA", "bs-Latn-BA", "bs_Latn", "bs-Latn", "bs_BA", "bs-BA", "bs"]);
        assert_eq!(names(l("sr")), ["sr", "sr_Cyrl", "sr-Cyrl"]);
        // A four-character subtag that isn't letters is no script.
        assert_eq!(names(l("de-1996")), ["de_1996", "de-1996", "de"]);
        // A variant after the region is looked up without the region before the region alone
        // (`ca-ES-valencia` is the `ca-valencia` pack's), and the region alone still is `ca-ES`.
        assert_eq!(names(l("ca-ES-valencia")), ["ca_ES_valencia", "ca-ES-valencia", "ca_valencia", "ca-valencia", "ca_ES", "ca-ES", "ca"]);
        assert_eq!(names(l("ca-ES")), ["ca_ES", "ca-ES", "ca"]);
        // Any variant within the length limit counts, known or not: `sr-RS-ijekavsk` (14 bytes)
        // keeps it, so its names are the full one, without the region, the region alone, the bare one, then the default script's.
        assert_eq!(l("sr-RS-ijekavsk").as_str(), "sr-rs-ijekavsk");
        assert_eq!(
            names(l("sr-RS-ijekavsk")),
            ["sr_RS_ijekavsk", "sr-RS-ijekavsk", "sr_ijekavsk", "sr-ijekavsk", "sr_RS", "sr-RS", "sr", "sr_Cyrl", "sr-Cyrl"]
        );
        // With a script the same variant passes the length limit (15 bytes), and is cut by it.
        assert_eq!(l("sr-Cyrl-RS-ijekavsk").as_str(), "sr-cyrl-rs");
        // A variant that fits with the default script is looked up without the region too, script-less as well.
        let n = names(l("sr-Cyrl-RS-1994"));
        assert!(n.contains(&"sr_Cyrl_1994".to_string()), "{n:?}");
        assert!(n.contains(&"sr_1994".to_string()), "{n:?}");
        assert!(n.iter().position(|x| x == "sr_1994") < n.iter().position(|x| x == "sr_RS"), "{n:?}");
        assert_eq!(hyphenation_locales(l("ca-ES-valencia")), ["ca-es-valencia", "ca-valencia", "ca-es", "ca"]);
        assert_eq!(hyphenation_locales(l("fr-CA")), ["fr-ca", "fra-ca", "fre-ca", "fr", "fra", "fre"]);
        assert_eq!(hyphenation_locales(l("sr-Latn")), ["sr-latn"]);
        assert_eq!(hyphenation_locales(l("sr-Cyrl")), ["sr-cyrl", "sr"]);
    }

    #[test]
    fn canonical_packs_keep_legacy_filename_candidates() {
        assert_eq!(names_with_aliases(l("he-IL")), ["he_IL", "he-IL", "iw_IL", "heb_IL", "iw-IL", "heb-IL", "he", "iw", "heb"]);
        assert_eq!(hyphenation_locales(l("he-IL")), ["he-il", "iw-il", "heb-il", "he", "iw", "heb"]);
    }

    #[test]
    fn unusable_installed_dictionaries_leave_alias_spelling_available() {
        let root = std::env::temp_dir().join(format!("craft-proof-legacy-embedded-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let (legacy_aff, legacy_dic) = (root.join("iw_XY.aff"), root.join("iw_XY.dic"));
        let (canonical_aff, canonical_dic) = (root.join("he_XY.aff"), root.join("he_XY.dic"));
        let locale = l("he-XY");
        let names = names_with_aliases(locale);
        let embedded = [crate::packs::EmbeddedPack { locale: "iw", aff: b"SET UTF-8\n", dic: b"1\nlegacyword\n", patterns: "", nonstandard: "" }];

        for (aff, dic) in [(&canonical_aff, &canonical_dic), (&legacy_aff, &legacy_dic)] {
            for (affix, dictionary) in [("SET UTF-8\n", "0\n"), ("SET SHIFT_JIS\n", "1\nlegacyword\n")] {
                std::fs::write(aff, affix).unwrap();
                std::fs::write(dic, dictionary).unwrap();
                let (loaded, file, _) = load_candidates(locale, &names, vec![(aff.clone(), dic.clone())], &embedded);
                assert!(loaded.check("legacyword"), "{affix}");
                assert!(file.is_none());
            }
        }

        std::fs::write(&canonical_aff, "SET UTF-8\n").unwrap();
        std::fs::write(&canonical_dic, "0\n").unwrap();
        std::fs::write(&legacy_aff, "SET UTF-8\n").unwrap();
        std::fs::write(&legacy_dic, "1\nlegacyword\n").unwrap();
        let (loaded, file, _) = load_candidates(locale, &names, vec![(canonical_aff, canonical_dic), (legacy_aff, legacy_dic.clone())], &[]);
        assert!(loaded.check("legacyword"));
        assert_eq!(file, Some(legacy_dic));
        let _ = std::fs::remove_dir_all(root);
    }
}
