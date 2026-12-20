//! The user dictionaries and the Ignore All lists: in-memory word lists per language and file,
//! the custom-dictionary files with their removed-words siblings, and dictionary locks.
//!
//! Every word list is a [`UserList`]: a language key (`*` for every language) and the file it is
//! kept in. [`UserList::all_languages`] is the user dictionary [`add_word`], [`remove_word`],
//! [`user_dictionary`], [`load_user_dictionary`] and [`save_user_dictionary`] work on. A list
//! holds added words and removed words: a removed word is misspelled even where the language's
//! dictionary knows it.
//!
//! Entries are kept as written, lower case and composed; tildes in them (hyphenation points,
//! `ex~am~ple`) are left out when a word is looked up, and `\~` stands for a literal tilde. What
//! the tildes mean for hyphenation is the app's.

use super::{DICTIONARY_GENERATION, ProofLang, composed};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{OnceLock, PoisonError, RwLock, RwLockReadGuard, RwLockWriteGuard};

/// The language key of the lists that apply to every language.
pub const ALL_LANGUAGES: &str = "*";

/// One user word list: a language key and the file it is kept in.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct UserList {
    language: String,
    file: Option<PathBuf>,
}

impl UserList {
    /// The list of `language` (a BCP 47 tag, compared in lower case with `_` read as `-`; `*` or
    /// empty for every language) kept in `file`. `None` keeps it in memory only.
    pub fn new(language: &str, file: Option<&Path>) -> Self {
        UserList { language: language_key(language), file: file.map(Path::to_path_buf) }
    }

    /// The user dictionary of every language that has no file of its own: the one [`add_word`]
    /// and [`load_user_dictionary`] use.
    pub fn all_languages() -> Self {
        UserList { language: ALL_LANGUAGES.to_string(), file: None }
    }

    /// The language key: a lower-case tag, or [`ALL_LANGUAGES`].
    pub fn language(&self) -> &str {
        &self.language
    }

    /// The file the list is kept in.
    pub fn file(&self) -> Option<&Path> {
        self.file.as_deref()
    }
}

/// `language` as a key: lower case, `_` read as `-`, [`ALL_LANGUAGES`] when empty.
fn language_key(language: &str) -> String {
    let key = language.trim().to_ascii_lowercase().replace('_', "-");
    if key.is_empty() { ALL_LANGUAGES.to_string() } else { key }
}

/// The words of one [`UserList`], each kept under its lookup key ([`lookup_key`]) as written.
#[derive(Default)]
struct Words {
    added: BTreeMap<String, String>,
    removed: BTreeMap<String, String>,
    /// Keys taken out of each list since its file was last read or saved, so a merge with the
    /// file doesn't bring them back, each with the [`TOMBSTONES`] value of when it was taken out.
    dropped_added: HashMap<String, u64>,
    dropped_removed: HashMap<String, u64>,
}

/// Counts keys taken out of a list, so a save forgets only the ones it wrote: a key taken out
/// again while the files were being written stays out.
static TOMBSTONES: AtomicU64 = AtomicU64::new(0);

/// Mark `key` as taken out of a list ([`Words::dropped_added`]).
fn drop_key(dropped: &mut HashMap<String, u64>, key: String) {
    dropped.insert(key, TOMBSTONES.fetch_add(1, Ordering::Relaxed));
}

/// Forget the keys of `saved` (a copy taken before a save) that weren't taken out again since.
fn forget_saved(dropped: &mut HashMap<String, u64>, saved: &HashMap<String, u64>) {
    dropped.retain(|k, n| saved.get(k) != Some(n));
}

impl Words {
    fn is_empty(&self) -> bool {
        self.added.is_empty() && self.removed.is_empty()
    }

    /// Put `entry` on the added list (`removed` false) or the removed list, taking it off the
    /// other. Returns whether anything changed.
    fn put(&mut self, entry: String, removed: bool) -> bool {
        let key = lookup_key(&entry);
        let (to, to_dropped, from, from_dropped) = if removed {
            (&mut self.removed, &mut self.dropped_removed, &mut self.added, &mut self.dropped_added)
        } else {
            (&mut self.added, &mut self.dropped_added, &mut self.removed, &mut self.dropped_removed)
        };
        if !to.contains_key(&key) && to.len() >= MAX_CUSTOM_WORDS {
            return false;
        }
        let moved = from.remove(&key).is_some();
        if moved {
            drop_key(from_dropped, key.clone());
        }
        to_dropped.remove(&key);
        if to.get(&key) == Some(&entry) {
            return moved;
        }
        to.insert(key, entry);
        true
    }

    /// Take `key` off the added list, or with `removed` off the removed list.
    fn take(&mut self, key: &str, removed: bool) -> bool {
        let (list, dropped) = if removed { (&mut self.removed, &mut self.dropped_removed) } else { (&mut self.added, &mut self.dropped_added) };
        let taken = list.remove(key).is_some();
        if taken {
            drop_key(dropped, key.to_string());
        }
        taken
    }
}

/// Every word list, in the order they were first used ([`UserList::all_languages`] first), and
/// the Ignore All lists by language key.
struct Store {
    order: Vec<UserList>,
    words: HashMap<UserList, Words>,
    ignored: HashMap<String, HashSet<String>>,
}

impl Store {
    fn words_mut(&mut self, list: &UserList) -> &mut Words {
        let order = &mut self.order;
        self.words.entry(list.clone()).or_insert_with(|| {
            order.push(list.clone());
            Words::default()
        })
    }

    fn all_languages_mut(&mut self) -> &mut Words {
        self.words_mut(&UserList::all_languages())
    }

    /// The lists in order, with their words.
    fn lists(&self) -> impl Iterator<Item = (&UserList, &Words)> {
        self.order.iter().filter_map(|l| self.words.get(l).map(|w| (l, w)))
    }
}

fn store() -> &'static RwLock<Store> {
    static S: OnceLock<RwLock<Store>> = OnceLock::new();
    S.get_or_init(|| {
        let mut s = Store { order: Vec::new(), words: HashMap::new(), ignored: HashMap::new() };
        s.all_languages_mut();
        RwLock::new(s)
    })
}

fn read() -> RwLockReadGuard<'static, Store> {
    store().read().unwrap_or_else(PoisonError::into_inner)
}

fn write() -> RwLockWriteGuard<'static, Store> {
    store().write().unwrap_or_else(PoisonError::into_inner)
}

fn changed() {
    DICTIONARY_GENERATION.fetch_add(1, Ordering::Relaxed);
}

/// The key a word has in the user dictionary and the Ignore All list: lower case and composed
/// (NFC), as spelling looks words up (`composed`). A word added, ignored, removed or loaded
/// decomposed (`zqprue\u{301}ba`) is then the same entry as its composed form (`zqpruéba`), and
/// the other way round (#3562 review).
fn dictionary_key(w: &str) -> String {
    composed(&w.to_lowercase()).into_owned()
}

/// `word` (from the text) as it is looked up: its [`dictionary_key`], with a typographic
/// apostrophe read as `'`. Tildes in it are letters.
fn query_key(word: &str) -> String {
    fold_apostrophes(dictionary_key(word))
}

fn fold_apostrophes(s: String) -> String {
    if s.contains('’') { s.replace('’', "'") } else { s }
}

/// `entry` (as written in a list) as it is looked up: without its tildes, a `\~` read as a
/// literal tilde, and a typographic apostrophe read as `'`.
fn lookup_key(entry: &str) -> String {
    if !entry.contains('~') {
        return fold_apostrophes(entry.to_string());
    }
    let mut out = String::with_capacity(entry.len());
    let mut chars = entry.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' if chars.peek() == Some(&'~') => {
                out.push('~');
                chars.next();
            }
            '~' => {}
            c => out.push(c),
        }
    }
    fold_apostrophes(out)
}

/// Add a word to the user dictionary ("Add to Dictionary"). It applies to every language.
pub fn add_word(w: &str) {
    if write().all_languages_mut().put(dictionary_key(w), false) {
        changed();
    }
}

/// Take a word out of the user dictionary (File › Options › Proofing). Returns whether it was there.
pub fn remove_word(w: &str) -> bool {
    let removed = write().all_languages_mut().take(&lookup_key(&dictionary_key(w)), false);
    if removed {
        changed();
    }
    removed
}

/// Add `w` to the added words of `list`, taking it off its removed words. A word
/// [`custom_word`] refuses isn't added. Returns whether the list changed.
pub fn add_word_in(list: &UserList, w: &str) -> bool {
    put_in(list, w, false)
}

/// Mark `w` misspelled in `list`: put it on the list's removed words (it is misspelled even where
/// the dictionary knows it), taking it off its added words. A word [`custom_word`] refuses isn't
/// put on. Returns whether the list changed.
pub fn mark_misspelled_in(list: &UserList, w: &str) -> bool {
    put_in(list, w, true)
}

fn put_in(list: &UserList, w: &str, removed: bool) -> bool {
    let Some(entry) = custom_word(w) else { return false };
    let done = write().words_mut(list).put(entry, removed);
    if done {
        changed();
    }
    done
}

/// Take `w` off both word lists of `list`. Returns whether it was on one.
pub fn forget_word_in(list: &UserList, w: &str) -> bool {
    let key = lookup_key(&dictionary_key(w.trim()));
    let mut s = write();
    let words = s.words_mut(list);
    let taken = words.take(&key, false) | words.take(&key, true);
    drop(s);
    if taken {
        changed();
    }
    taken
}

/// The added words of `list`, as written, sorted.
pub fn added_words_in(list: &UserList) -> Vec<String> {
    sorted(read().words.get(list).map(|w| &w.added))
}

/// The removed words of `list`, as written, sorted.
pub fn removed_words_in(list: &UserList) -> Vec<String> {
    sorted(read().words.get(list).map(|w| &w.removed))
}

fn sorted(words: Option<&BTreeMap<String, String>>) -> Vec<String> {
    let mut v: Vec<String> = words.map(|w| w.values().cloned().collect()).unwrap_or_default();
    v.sort();
    v
}

/// Every word list in use: [`UserList::all_languages`], then the others in the order they were
/// first used.
pub fn user_lists() -> Vec<UserList> {
    read().order.clone()
}

/// Forget `list` and its words; its files stay. [`UserList::all_languages`] is only emptied.
/// Returns whether it was in use.
pub fn drop_user_list(list: &UserList) -> bool {
    let mut s = write();
    if *list == UserList::all_languages() {
        s.words.insert(list.clone(), Words::default());
    } else if s.words.remove(list).is_some() {
        s.order.retain(|l| l != list);
    } else {
        return false;
    }
    drop(s);
    changed();
    true
}

/// Words in the user dictionary.
pub fn user_dictionary() -> Vec<String> {
    added_words_in(&UserList::all_languages())
}

/// Ignore a word everywhere until the app closes ("Ignore All"). Unlike [`add_word`] it isn't
/// part of the user dictionary: it is never listed, saved or loaded, as in Word.
pub fn ignore_word(w: &str) {
    ignore_word_in(ALL_LANGUAGES, w);
}

/// Ignore a word in `language` (a BCP 47 tag, or [`ALL_LANGUAGES`]) until the app closes, like
/// [`ignore_word`].
pub fn ignore_word_in(language: &str, w: &str) {
    let key = query_key(w);
    if write().ignored.entry(language_key(language)).or_default().insert(key) {
        changed();
    }
}

/// Stop ignoring a word in `language` (a tag, or [`ALL_LANGUAGES`]). Returns whether it was
/// ignored there.
pub fn unignore_word(language: &str, w: &str) -> bool {
    let key = query_key(w);
    let removed = write().ignored.get_mut(&language_key(language)).is_some_and(|i| i.remove(&key));
    if removed {
        changed();
    }
    removed
}

/// The words ignored in `language` (a tag, or [`ALL_LANGUAGES`]; that key's only, not a shorter
/// tag's), sorted.
pub fn ignored_words(language: &str) -> Vec<String> {
    let mut v: Vec<String> = read().ignored.get(&language_key(language)).map(|i| i.iter().cloned().collect()).unwrap_or_default();
    v.sort();
    v
}

thread_local! {
    static WITHOUT_USER_WORDS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Run `f` with every user word list and Ignore All list left out of spelling on this thread:
/// [`crate::is_correct_in`], [`crate::suggest_in`], [`crate::check_text`] and the other checks
/// answer from the dictionaries alone. An app that decides the order of its own word lists asks
/// this way.
pub fn without_user_words<R>(f: impl FnOnce() -> R) -> R {
    struct Restore(bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            WITHOUT_USER_WORDS.with(|w| w.set(self.0));
        }
    }
    let _restore = Restore(WITHOUT_USER_WORDS.with(|w| w.replace(true)));
    f()
}

fn user_words_left_out() -> bool {
    WITHOUT_USER_WORDS.with(std::cell::Cell::get)
}

/// Is `lower` (a lower-case word) an added word of an all-languages list, or ignored in every
/// language? It is looked up composed, as the entries are kept ([`dictionary_key`]).
pub(crate) fn in_user_dictionary(lower: &str) -> bool {
    if user_words_left_out() {
        return false;
    }
    let key = fold_apostrophes(composed(lower).into_owned());
    let s = read();
    s.lists().any(|(l, w)| l.language == ALL_LANGUAGES && w.added.contains_key(&key))
        || s.ignored.get(ALL_LANGUAGES).is_some_and(|i| i.contains(&key))
}

/// What the user word lists say about `word` in `lang`: `Some(true)` added or ignored,
/// `Some(false)` removed, `None` when no list names it. The lists of `lang`'s tag ([`list_tag`])
/// are asked first, then those of each shorter tag (`fr-ca`, then `fr`), then the all-languages ones, each
/// key's in the order they were first used; the first list naming the word decides. Ignored words
/// come after every list.
pub(crate) fn user_verdict(word: &str, lang: ProofLang) -> Option<bool> {
    user_verdict_for_tag(word, &list_tag(lang))
}

/// [`user_verdict`] for a run tagged `tag`: its lists first, then each shorter tag's.
pub(crate) fn user_verdict_for_tag(word: &str, tag: &str) -> Option<bool> {
    if user_words_left_out() {
        return None;
    }
    let s = read();
    if s.words.values().all(Words::is_empty) && s.ignored.values().all(HashSet::is_empty) {
        return None;
    }
    let key = query_key(word);
    let chain = language_chain(tag);
    for k in &chain {
        for (_, words) in s.lists().filter(|(l, _)| l.language == *k) {
            if words.added.contains_key(&key) {
                return Some(true);
            }
            if words.removed.contains_key(&key) {
                return Some(false);
            }
        }
    }
    chain.iter().any(|k| s.ignored.get(k).is_some_and(|i| i.contains(&key))).then_some(true)
}

/// The tag whose lists `lang` asks first: its own region's for the Englishes and the Spanish
/// varieties (English with no region is `en-us`), else [`ProofLang::tag`].
pub(crate) fn list_tag(lang: ProofLang) -> std::borrow::Cow<'static, str> {
    let regional = match lang {
        ProofLang::En => "en-us",
        ProofLang::EnGb => "en-gb",
        ProofLang::EnAu => "en-au",
        ProofLang::EnCa => "en-ca",
        ProofLang::EsMx => "es-mx",
        ProofLang::Es419 => "es-419",
        ProofLang::EsUy => "es-uy",
        _ => return lang.tag(),
    };
    std::borrow::Cow::Borrowed(regional)
}

/// The language keys asked for `tag`: the tag, each shorter tag, then [`ALL_LANGUAGES`].
fn language_chain(tag: &str) -> Vec<String> {
    let tag = language_key(tag);
    let mut out = Vec::new();
    let mut t = tag.as_str();
    while !t.is_empty() && t != ALL_LANGUAGES {
        out.push(t.to_string());
        t = t.rfind('-').and_then(|i| t.get(..i)).unwrap_or("");
    }
    out.push(ALL_LANGUAGES.to_string());
    out
}

/// Longest custom-dictionary word kept, in characters (mirrors `file.options` validation).
/// Tildes in an entry don't count.
pub const MAX_CUSTOM_WORD_CHARS: usize = 64;
/// Most custom-dictionary words read from one file (caps a hostile file).
const MAX_CUSTOM_WORDS: usize = 100_000;
/// Largest custom-dictionary file read, in bytes (caps a hostile file).
const MAX_CUSTOM_FILE_BYTES: u64 = 1_000_000;

/// `w` as a custom-dictionary word: trimmed and lower-cased, or `None` when it isn't a single
/// word of at most [`MAX_CUSTOM_WORD_CHARS`] characters, tildes left out (empty, only tildes,
/// spaces, control characters, or bytes that weren't UTF-8). Tildes stay in the entry.
/// Adding and loading both use it, so a word that can be added is never dropped on the next load.
pub fn custom_word(w: &str) -> Option<String> {
    let w = w.trim();
    let letters = w.chars().filter(|&c| c != '~').count();
    if letters == 0 || letters > MAX_CUSTOM_WORD_CHARS || w.chars().any(|c| c.is_whitespace() || c.is_control() || c == char::REPLACEMENT_CHARACTER) {
        return None;
    }
    Some(dictionary_key(w))
}

/// The valid words of the custom-dictionary file at `path`, reading at most
/// [`MAX_CUSTOM_FILE_BYTES`] of it and keeping at most [`MAX_CUSTOM_WORDS`]. A missing or
/// unreadable file reads as no words.
pub(super) fn read_dictionary_file(path: &Path) -> Vec<String> {
    let mut bytes = Vec::new();
    let Ok(file) = std::fs::File::open(path) else { return Vec::new() };
    // `take` bounds the read itself, so a huge file is never read whole.
    if file.take(MAX_CUSTOM_FILE_BYTES).read_to_end(&mut bytes).is_err() {
        return Vec::new();
    }
    // Lossy: a cut multi-byte tail becomes U+FFFD and is skipped by validation below,
    // instead of discarding the whole file.
    String::from_utf8_lossy(&bytes).lines().filter_map(custom_word).take(MAX_CUSTOM_WORDS).collect()
}

/// The words of the file at `path`, or an error: the file's own (`NotFound` when it is missing),
/// or `InvalidData` when it is over [`MAX_CUSTOM_FILE_BYTES`] or [`MAX_CUSTOM_WORDS`].
fn read_words_whole(path: &Path) -> std::io::Result<Vec<String>> {
    let mut bytes = Vec::new();
    std::fs::File::open(path)?.take(MAX_CUSTOM_FILE_BYTES + 1).read_to_end(&mut bytes)?;
    let too_large = |what: String| std::io::Error::new(std::io::ErrorKind::InvalidData, format!("{} has {what}", path.display()));
    if bytes.len() as u64 > MAX_CUSTOM_FILE_BYTES {
        return Err(too_large(format!("more than {MAX_CUSTOM_FILE_BYTES} bytes")));
    }
    let words: Vec<String> = String::from_utf8_lossy(&bytes).lines().filter_map(custom_word).collect();
    if words.len() > MAX_CUSTOM_WORDS {
        return Err(too_large(format!("more than {MAX_CUSTOM_WORDS} words")));
    }
    Ok(words)
}

/// [`read_words_whole`], with a missing file read as no words.
fn read_words_or_none(path: &Path) -> std::io::Result<Vec<String>> {
    match read_words_whole(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        other => other,
    }
}

/// Read custom-dictionary words from a file into the user dictionary (one word per line;
/// blank lines are skipped). A missing file reads as empty; a hostile file is capped,
/// never a panic and never an error that stops startup. Returns the words added.
pub fn load_user_dictionary(path: &Path) -> Vec<String> {
    let words = read_dictionary_file(path);
    let mut s = write();
    let set = s.all_languages_mut();
    let mut added = Vec::new();
    for w in words {
        let key = lookup_key(&w);
        if set.added.contains_key(&key) || set.removed.contains_key(&key) || set.added.len() >= MAX_CUSTOM_WORDS {
            continue;
        }
        // Read back from the file, the word is no longer one this process took off.
        set.dropped_added.remove(&key);
        set.added.insert(key, w.clone());
        added.push(w);
    }
    drop(s);
    if !added.is_empty() {
        changed();
    }
    added
}

/// Write the user dictionary to a file (one word per line, sorted), creating its folder.
///
/// Words another process (a second window, the MCP bridge) saved to the file since it was loaded
/// are merged in first, so neither loses the other's words; `removed` (words just taken out) stay
/// out. The file is replaced atomically: written beside it, then renamed over it. Errors (a
/// read-only folder, a full disk) go back to the caller; the in-memory words are kept.
pub fn save_user_dictionary(path: &Path, removed: &[String]) -> std::io::Result<()> {
    save_user_dictionary_bounded(path, removed, MAX_CUSTOM_FILE_BYTES)
}

/// Never replace a readable dictionary with a merged file startup would truncate.
/// The parameter permits a small fixture for the same persistence boundary.
fn save_user_dictionary_bounded(path: &Path, removed: &[String], max_bytes: u64) -> std::io::Result<()> {
    let removed: HashSet<String> = removed.iter().map(|w| lookup_key(&dictionary_key(w))).collect();
    let on_disk = read_dictionary_file(path);
    let mut s = write();
    let set = s.all_languages_mut();
    let mut merged = false;
    for w in on_disk {
        let key = lookup_key(&w);
        if set.added.len() >= MAX_CUSTOM_WORDS {
            break;
        }
        // A word this process took off or removed stays off, as in [`save_user_list`].
        if !removed.contains(&key) && !set.added.contains_key(&key) && !set.removed.contains_key(&key) && !set.dropped_added.contains_key(&key) {
            set.added.insert(key, w);
            merged = true;
        }
    }
    for w in &removed {
        merged |= set.added.remove(w).is_some();
    }
    let words = sorted(Some(&set.added));
    let dropped = set.dropped_added.clone();
    drop(s);
    if merged {
        changed();
    }
    write_words(path, &words, max_bytes)?;
    // The file written is the baseline: a word taken off and saved that another process adds
    // back is merged in by the next save, as in [`save_user_list`].
    forget_saved(&mut write().all_languages_mut().dropped_added, &dropped);
    Ok(())
}

/// Write `words` to `path`, one a line, creating its folder; refused with `InvalidData` when the
/// file would be over `max_bytes`, which a load would cut short. The file is written beside
/// `path`, then renamed over it.
fn write_words(path: &Path, words: &[String], max_bytes: u64) -> std::io::Result<()> {
    write_encoded_words(path, &encode_words(words, max_bytes)?)
}

fn encode_words(words: &[String], max_bytes: u64) -> std::io::Result<String> {
    let mut out = String::new();
    for w in words {
        out.push_str(w);
        out.push('\n');
        if out.len() as u64 > max_bytes {
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "the merged custom dictionary exceeds its readable file size"));
        }
    }
    Ok(out)
}

fn write_encoded_words(path: &Path, out: &str) -> std::io::Result<()> {
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir)?;
    }
    // Unique per write: two saves of one file in this process (two threads) never share it. The
    // name doesn't repeat the file's own, so a file whose name is near the length limit still saves.
    static WRITES: AtomicU64 = AtomicU64::new(0);
    let tmp = path.with_file_name(format!(".dictionary-{}-{}.tmp", std::process::id(), WRITES.fetch_add(1, Ordering::Relaxed)));
    let written = std::fs::write(&tmp, out).and_then(|()| std::fs::rename(&tmp, path));
    if written.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    written
}

/// The file the removed words of the dictionary at `path` are kept in: `<stem>.removed.txt`
/// beside `<stem>.txt` (`<name>.removed` for a file with no extension). Readers of the main
/// file alone never see removed words as added.
pub fn removed_words_file(path: &Path) -> PathBuf {
    let name = match (path.file_stem(), path.extension()) {
        (Some(stem), Some(ext)) => format!("{}.removed.{}", stem.to_string_lossy(), ext.to_string_lossy()),
        _ => format!("{}.removed", path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()),
    };
    path.with_file_name(name)
}

fn no_file() -> std::io::Error {
    std::io::Error::new(std::io::ErrorKind::InvalidInput, "this user word list has no file")
}

/// Read the file of `list` and its removed-words file ([`removed_words_file`]) into `list`,
/// replacing its words. A missing removed-words file means no removed words. Errors: the list
/// has no file (`InvalidInput`), the main file is missing (`NotFound`), either file is over the
/// caps (`InvalidData`) or can't be read; the list keeps its words then.
pub fn load_user_list(list: &UserList) -> std::io::Result<()> {
    let path = list.file().ok_or_else(no_file)?;
    let added = read_words_whole(path)?;
    let removed = read_words_or_none(&removed_words_file(path))?;
    let mut words = Words::default();
    for w in added {
        words.added.insert(lookup_key(&w), w);
    }
    for w in removed {
        let key = lookup_key(&w);
        if !words.added.contains_key(&key) {
            words.removed.insert(key, w);
        }
    }
    let mut s = write();
    let slot = s.words_mut(list);
    let same = slot.added == words.added && slot.removed == words.removed;
    *slot = words;
    drop(s);
    if !same {
        changed();
    }
    Ok(())
}

/// Write `list` to its file and its removed words to [`removed_words_file`] (created only once
/// there are removed words), creating the folder. Words another process saved to either file
/// since this one read it are merged in first, unless this process took them off that list or
/// has them on the other; words taken off stay off. Each file is replaced atomically, the main
/// file first. A file over the caps, or a merge that would be, is never written: its error
/// (`InvalidData`) comes back, as does any write error, and the words in memory are kept.
pub fn save_user_list(list: &UserList) -> std::io::Result<()> {
    save_user_list_bounded(list, MAX_CUSTOM_FILE_BYTES, MAX_CUSTOM_WORDS)
}

fn save_user_list_bounded(list: &UserList, max_bytes: u64, max_words: usize) -> std::io::Result<()> {
    let path = list.file().ok_or_else(no_file)?;
    let sibling = removed_words_file(path);
    let on_disk_added = read_words_or_none(path)?;
    let on_disk_removed = read_words_or_none(&sibling)?;
    let mut s = write();
    let words = s.words_mut(list);
    // The words another process saved that this one hasn't seen or taken off, per list.
    let unseen = |on_disk: Vec<String>, dropped: &HashMap<String, u64>| -> BTreeMap<String, String> {
        on_disk
            .into_iter()
            .map(|w| (lookup_key(&w), w))
            .filter(|(key, _)| !dropped.contains_key(key) && !words.added.contains_key(key) && !words.removed.contains_key(key))
            .collect()
    };
    let new_added = unseen(on_disk_added, &words.dropped_added);
    let mut new_removed = unseen(on_disk_removed, &words.dropped_removed);
    // A word on both files is added, as [`load_user_list`] reads it.
    new_removed.retain(|key, _| !new_added.contains_key(key));
    if words.added.len() + new_added.len() > max_words || words.removed.len() + new_removed.len() > max_words {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, format!("the merged dictionary would have more than {max_words} words")));
    }
    let merged = !new_added.is_empty() || !new_removed.is_empty();
    words.added.extend(new_added);
    words.removed.extend(new_removed);
    let (added, removed) = (sorted(Some(&words.added)), sorted(Some(&words.removed)));
    let (dropped_added, dropped_removed) = (words.dropped_added.clone(), words.dropped_removed.clone());
    drop(s);
    if merged {
        changed();
    }
    // Preflight both payloads: a deterministic save rejection must not replace either file.
    let added = encode_words(&added, max_bytes)?;
    let removed = encode_words(&removed, max_bytes)?;
    write_encoded_words(path, &added)?;
    if !removed.is_empty() || sibling.exists() {
        write_encoded_words(&sibling, &removed)?;
    }
    let mut s = write();
    let words = s.words_mut(list);
    forget_saved(&mut words.dropped_added, &dropped_added);
    forget_saved(&mut words.dropped_removed, &dropped_removed);
    Ok(())
}

/// The lock file of the dictionary at `path`: `<file>.lock` beside it.
pub fn lock_file(path: &Path) -> PathBuf {
    let mut name = path.file_name().map(std::ffi::OsStr::to_os_string).unwrap_or_default();
    name.push(".lock");
    path.with_file_name(name)
}

/// Who holds a dictionary's lock, read from its lock file.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct DictionaryLock {
    /// The lock file.
    pub file: PathBuf,
    /// The app that took it, as it named itself; the whole first line when it can't be read.
    pub app: String,
    /// Its process id.
    pub pid: Option<u32>,
    /// When it took the lock.
    pub since: Option<chrono::DateTime<chrono::FixedOffset>>,
}

/// What [`lock_dictionary`] did.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum LockOutcome {
    /// This process holds the lock (it took it now or earlier).
    Locked,
    /// Another process holds it, or this one under another path; it is left alone.
    HeldBy(DictionaryLock),
}

/// A lock this process holds: the text it wrote and the open lock file, which keeps a shared OS
/// lock on it until it is dropped.
struct OwnLock {
    text: String,
    file: std::fs::File,
}

/// Locks this process holds, so a second [`lock_dictionary`] on the same path reports
/// [`LockOutcome::Locked`] and [`unlock_dictionary`] removes only a lock file that is its own.
fn own_locks() -> &'static std::sync::Mutex<HashMap<PathBuf, OwnLock>> {
    static L: OnceLock<std::sync::Mutex<HashMap<PathBuf, OwnLock>>> = OnceLock::new();
    L.get_or_init(Default::default)
}

/// Most characters of the app name a lock file holds.
const MAX_LOCK_APP_CHARS: usize = 256;
/// Most bytes of a lock file read: more than this process ever writes (the app name, a pid and
/// a time), so its own lock reads back whole.
const MAX_LOCK_FILE_BYTES: u64 = MAX_LOCK_APP_CHARS as u64 * 4 + 64;
/// How often [`lock_dictionary`] starts over when the lock file is replaced or removed while it
/// takes the lock.
const LOCK_ATTEMPTS: usize = 3;

/// The text of the lock file `lock` (at most [`MAX_LOCK_FILE_BYTES`] of it); `None` when there is
/// none. Other read errors come back, so a lock this process holds isn't taken for gone.
fn lock_text(lock: &Path) -> std::io::Result<Option<String>> {
    let file = match std::fs::File::open(lock) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    read_lock_text(&file).map(Some)
}

/// The text of the open lock file `file`, read from its start.
fn read_lock_text(mut file: &std::fs::File) -> std::io::Result<String> {
    use std::io::Seek;
    file.seek(std::io::SeekFrom::Start(0))?;
    let mut bytes = Vec::new();
    file.take(MAX_LOCK_FILE_BYTES + 1).read_to_end(&mut bytes)?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

/// Do `a` and `b` describe the same file? Where std gives no file identity (Windows), the same
/// length and modification time stand in for it.
fn same_file(a: &std::fs::Metadata, b: &std::fs::Metadata) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        a.dev() == b.dev() && a.ino() == b.ino()
    }
    #[cfg(not(unix))]
    {
        a.len() == b.len() && a.modified().ok() == b.modified().ok()
    }
}

/// Does `lock` still name the open file `file`? False when it is gone or names another file.
fn names_file(lock: &Path, file: &std::fs::File) -> std::io::Result<bool> {
    match std::fs::metadata(lock) {
        Ok(at_path) => Ok(same_file(&file.metadata()?, &at_path)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

/// Is `own` still the lock at `lock`: the path names its file and the file holds its text?
fn still_own(lock: &Path, own: &OwnLock) -> std::io::Result<bool> {
    Ok(names_file(lock, &own.file)? && lock_text(lock)?.as_ref() == Some(&own.text))
}

/// Lock the dictionary at `path` for this process. The lock is [`lock_file`], holding
/// `<app> <pid> <RFC 3339 time>` (spaces in `app` become `-`, and it is cut to 256 characters),
/// which this process keeps open with a shared OS lock until [`unlock_dictionary`] or its exit.
///
/// A lock file with a holder (its OS lock taken) comes back as [`LockOutcome::HeldBy`]. A lock
/// file nobody holds is taken over: the app that wrote it is gone, so a crashed or force-quit
/// app's lock clears itself, since its OS lock goes with the process. A lock this process took
/// is [`LockOutcome::Locked`] again while the file is still the one it wrote. On a volume without
/// file locks, a lock file that exists is never taken over. Errors are the file system's (a
/// read-only folder, or the lock file can't be read, which leaves a lock this process holds its
/// own); on the web, `Unsupported`.
pub fn lock_dictionary(path: &Path, app: &str) -> std::io::Result<LockOutcome> {
    let lock = lock_file(path);
    let mut own = own_locks().lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(held) = own.get(&lock) {
        if still_own(&lock, held)? {
            return Ok(LockOutcome::Locked);
        }
        own.remove(&lock);
    }
    if cfg!(target_arch = "wasm32") {
        return Err(std::io::Error::new(std::io::ErrorKind::Unsupported, "dictionary locks need a file system"));
    }
    let app: String = app.chars().take(MAX_LOCK_APP_CHARS).map(|c| if c.is_whitespace() || c.is_control() { '-' } else { c }).collect();
    let now = chrono::DateTime::<chrono::Utc>::from(std::time::SystemTime::now()).to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let text = format!("{app} {} {now}\n", std::process::id());
    for _ in 0..LOCK_ATTEMPTS {
        match take_lock(&lock, &text)? {
            Taken::Yes(file) => {
                own.insert(lock, OwnLock { text, file });
                return Ok(LockOutcome::Locked);
            }
            Taken::Held => return Ok(held_by(path, lock)),
            Taken::Moved => {}
        }
    }
    Ok(held_by(path, lock))
}

/// What one attempt of [`take_lock`] did.
enum Taken {
    /// This process holds the lock file, open with a shared OS lock.
    Yes(std::fs::File),
    /// Another holder has it.
    Held,
    /// The lock file was replaced or removed meanwhile: try again.
    Moved,
}

/// One attempt at taking the lock file `lock` with `text`. It is created whole when missing.
/// Holders keep a shared OS lock, so getting the exclusive one means nobody holds the file: it is
/// rewritten with `text` under that lock, which is then traded for a shared one. Reading `text`
/// back through the handle proves no other process took the file over between the two.
fn take_lock(lock: &Path, text: &str) -> std::io::Result<Taken> {
    use std::fs::TryLockError;
    use std::io::Write;
    let created = match craft_atomic::write_new(lock, text.as_bytes()) {
        Ok(()) => true,
        // A lock file written but not flushed to disk is in place all the same.
        Err(e) if craft_atomic::written_but_not_flushed(&e) => true,
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => false,
        Err(e) => return Err(e),
    };
    let file = match std::fs::OpenOptions::new().read(true).write(true).open(lock) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Taken::Moved),
        // A lock file this process can't write is another's, and it can't be taken over.
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => return Ok(Taken::Held),
        Err(e) => return Err(e),
    };
    match file.try_lock() {
        Ok(()) => {}
        Err(TryLockError::WouldBlock) => return Ok(Taken::Held),
        // Without file locks nothing tells a live holder from a gone one: only a lock file this
        // attempt created is this process's.
        Err(TryLockError::Error(e)) if e.kind() == std::io::ErrorKind::Unsupported => {
            return Ok(if created && names_file(lock, &file)? { Taken::Yes(file) } else { Taken::Held });
        }
        Err(TryLockError::Error(e)) => return Err(e),
    }
    if !names_file(lock, &file)? {
        return Ok(Taken::Moved);
    }
    file.set_len(0)?;
    (&file).write_all(text.as_bytes())?;
    file.unlock()?;
    match file.try_lock_shared() {
        Ok(()) => {}
        Err(TryLockError::WouldBlock) => return Ok(Taken::Held),
        Err(TryLockError::Error(e)) => return Err(e),
    }
    if read_lock_text(&file)? != text {
        return Ok(Taken::Held);
    }
    Ok(if names_file(lock, &file)? { Taken::Yes(file) } else { Taken::Moved })
}

/// [`LockOutcome::HeldBy`] for the dictionary at `path` with lock file `lock`.
fn held_by(path: &Path, lock: PathBuf) -> LockOutcome {
    LockOutcome::HeldBy(dictionary_lock(path).unwrap_or(DictionaryLock { file: lock, app: String::new(), pid: None, since: None }))
}

/// Remove the lock this process holds on the dictionary at `path`: remove its lock file while it
/// still holds the OS lock, then release that. A lock file this process doesn't hold, or that is
/// no longer the one it wrote (another process's), is left alone. Returns whether a lock was
/// removed. A lock file that can't be read or removed is an error, and the lock stays this
/// process's, so the caller can try again.
pub fn unlock_dictionary(path: &Path) -> std::io::Result<bool> {
    let lock = lock_file(path);
    let mut own = own_locks().lock().unwrap_or_else(PoisonError::into_inner);
    let Some(held) = own.get(&lock) else { return Ok(false) };
    if !still_own(&lock, held)? {
        own.remove(&lock);
        return Ok(false);
    }
    match std::fs::remove_file(&lock) {
        Ok(()) => {
            own.remove(&lock);
            Ok(true)
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            own.remove(&lock);
            Ok(false)
        }
        Err(e) => Err(e),
    }
}

/// The lock on the dictionary at `path`, if its lock file exists; one that can't be read names
/// no app.
pub fn dictionary_lock(path: &Path) -> Option<DictionaryLock> {
    let file = lock_file(path);
    let text = match lock_text(&file) {
        Ok(text) => text?,
        Err(_) => return Some(DictionaryLock { file, app: String::new(), pid: None, since: None }),
    };
    let line = text.lines().next().unwrap_or("").trim().to_string();
    let mut parts = line.rsplitn(3, ' ');
    let since = parts.next().and_then(|t| chrono::DateTime::parse_from_rfc3339(t).ok());
    let pid = parts.next().and_then(|p| p.parse().ok());
    let app = parts.next().unwrap_or("").to_string();
    Some(match (since, pid) {
        (Some(since), Some(pid)) if !app.is_empty() => DictionaryLock { file, app, pid: Some(pid), since: Some(since) },
        _ => DictionaryLock { file, app: line, pid: None, since: None },
    })
}

/// Can't this process save the dictionary at `path`? True when the file exists and the system
/// refuses opening it for writing, or its folder refuses a new file (a save writes beside it and
/// renames). A missing file in a missing folder is not read-only: saving creates both.
pub fn is_dictionary_read_only(path: &Path) -> bool {
    if path.exists()
        && let Err(e) = std::fs::OpenOptions::new().append(true).open(path)
    {
        return craft_atomic::read_only_location(&e);
    }
    let dir = match path.parent() {
        Some(d) if d.as_os_str().is_empty() => Path::new("."),
        Some(d) => d,
        None => return false,
    };
    if !dir.is_dir() {
        return false;
    }
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let probe = dir.join(format!(".{name}.{}.probe", std::process::id()));
    match std::fs::OpenOptions::new().write(true).create_new(true).open(&probe) {
        Ok(_) => {
            let _ = std::fs::remove_file(&probe);
            false
        }
        Err(e) => craft_atomic::read_only_location(&e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_oversized_removed_list_preserves_both_dictionary_files() {
        crate::hold_dictionary_tests();
        let dir = std::env::temp_dir().join(format!("proof-removed-dictionary-limit-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("custom-dictionary.txt");
        let sibling = removed_words_file(&path);
        let (added, removed) = ("maple\n", "cedar\n");
        std::fs::write(&path, added).unwrap();
        std::fs::write(&sibling, removed).unwrap();

        let list = UserList::new("en", Some(&path));
        load_user_list(&list).unwrap();
        assert!(mark_misspelled_in(&list, "maple"));
        assert!(add_word_in(&list, "mint"));
        for (max_bytes, max_words) in [(MAX_CUSTOM_FILE_BYTES, 1), (added.len() as u64, MAX_CUSTOM_WORDS)] {
            let error = save_user_list_bounded(&list, max_bytes, max_words).unwrap_err();
            assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
            assert_eq!(std::fs::read_to_string(&path).unwrap(), added);
            assert_eq!(std::fs::read_to_string(&sibling).unwrap(), removed);
        }
        drop_user_list(&list);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn an_oversized_merged_dictionary_leaves_the_existing_file_intact() {
        crate::hold_dictionary_tests();
        let dir = std::env::temp_dir().join(format!("proof-dictionary-limit-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("custom-dictionary.txt");
        let (on_disk, in_memory) = ("zqvlimitdisk", "zqvlimitmemory");
        remove_word(on_disk);
        remove_word(in_memory);
        let original = format!("{on_disk}\n");
        std::fs::write(&path, &original).unwrap();
        add_word(in_memory);
        let limit = user_dictionary().iter().map(|word| word.len() as u64 + 1).sum();
        let error = save_user_dictionary_bounded(&path, &[], limit).unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), original, "a failed merge must preserve every previously saved word");
        assert!(user_dictionary().contains(&on_disk.to_string()), "words merged from the other process remain available for caller rollback");
        remove_word(on_disk);
        remove_word(in_memory);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
