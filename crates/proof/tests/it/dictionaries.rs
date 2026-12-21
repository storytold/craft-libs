//! User word lists per language and file, dictionary locks, hyphenation dictionaries in the
//! dictionaries folder, and the choice among a language's dictionaries.

#![cfg(not(target_arch = "wasm32"))]
#![allow(clippy::unwrap_used, clippy::expect_used)]

use craft_proof::patterns::Patterns;
use craft_proof::{DictionaryKind, DictionarySource, LockOutcome, ProofLang, UserList};
use std::path::Path;

fn lines(path: &Path) -> Vec<String> {
    std::fs::read_to_string(path).unwrap_or_default().lines().map(str::to_string).collect()
}

#[test]
fn per_language_lists_and_ignored_words_decide_before_the_dictionary() {
    let gb = UserList::new("en-GB", None);
    let all = UserList::new("*", None);
    let word = "zqxvolmerit";
    assert!(!craft_proof::is_correct_in(word, ProofLang::EnGb), "a nonsense word starts misspelled");

    assert!(craft_proof::add_word_in(&gb, word));
    assert!(craft_proof::is_correct_in(word, ProofLang::EnGb), "added for British English");
    assert!(!craft_proof::is_correct_in(word, ProofLang::En), "another English's list doesn't apply");
    assert!(!craft_proof::user_dictionary().contains(&word.to_string()), "the all-languages user dictionary is unchanged");

    // A removed word is misspelled even though the dictionary knows it, and never suggested.
    assert!(craft_proof::mark_misspelled_in(&gb, "the"));
    assert!(!craft_proof::is_correct_in("the", ProofLang::EnGb));
    assert!(craft_proof::without_user_words(|| craft_proof::is_correct_in("the", ProofLang::EnGb)), "the dictionary alone still knows it");
    assert!(!craft_proof::suggest_in("thw", 10, ProofLang::EnGb).iter().any(|s| s == "the"));
    assert!(craft_proof::is_correct_in("the", ProofLang::En));

    // The language's own list decides before an all-languages one.
    assert!(craft_proof::add_word_in(&all, "the"));
    assert!(!craft_proof::is_correct_in("the", ProofLang::EnGb));
    assert!(craft_proof::forget_word_in(&all, "the") && craft_proof::forget_word_in(&gb, "the"));

    // Tildes are kept in the entry and left out of the lookup.
    assert!(craft_proof::add_word_in(&gb, "zq~vex~tor"));
    assert!(craft_proof::is_correct_in("zqvextor", ProofLang::EnGb));
    assert!(craft_proof::added_words_in(&gb).contains(&"zq~vex~tor".to_string()));
    let long = "a".repeat(craft_proof::MAX_CUSTOM_WORD_CHARS);
    assert!(craft_proof::custom_word(&format!("{long}~~")).is_some(), "tildes don't count toward the length");
    assert!(craft_proof::custom_word("~~~").is_none());

    assert!(craft_proof::drop_user_list(&gb));
    assert!(!craft_proof::is_correct_in(word, ProofLang::EnGb));
}

#[test]
fn list_lookups_fold_apostrophes_keep_run_tags_and_ignore_per_language() {
    // A list of its own (another file), so the test beside it can't drop it mid-test.
    let gb = UserList::new("en-GB", Some(Path::new("proof-apostrophe-test.txt")));
    // A typographic apostrophe in the text matches an entry written with `'`.
    assert!(craft_proof::add_word_in(&gb, "zqx'neill"));
    assert!(craft_proof::is_correct_in("Zqx\u{2019}neill", ProofLang::EnGb));
    assert!(craft_proof::mark_misspelled_in(&gb, "don't"));
    assert!(!craft_proof::is_correct_in("don\u{2019}t", ProofLang::EnGb));
    assert!(craft_proof::forget_word_in(&gb, "don't"));

    // A run's own tag picks its list even where the proofing language has no such region.
    let nz = UserList::new("en-NZ", None);
    assert!(craft_proof::add_word_in(&nz, "zqxkiwiword"));
    assert!(craft_proof::is_correct_for("zqxkiwiword", Some("en-NZ")) && !craft_proof::is_correct_for("zqxkiwiword", Some("en-US")));
    assert!(craft_proof::drop_user_list(&nz));

    // Ignore All per language; the all-languages Ignore All of old callers stays as it was.
    let ignored = "zqxignorant";
    craft_proof::ignore_word_in("en-gb", ignored);
    assert!(craft_proof::is_correct_in(ignored, ProofLang::EnGb) && !craft_proof::is_correct_in(ignored, ProofLang::En));
    assert!(craft_proof::ignored_words("en-GB").contains(&ignored.to_string()));
    assert!(!craft_proof::ignored_words(craft_proof::ALL_LANGUAGES).contains(&ignored.to_string()));
    assert!(craft_proof::unignore_word("en-gb", ignored));
    assert!(!craft_proof::is_correct_in(ignored, ProofLang::EnGb), "no longer ignored");

    assert!(craft_proof::drop_user_list(&gb));
}

#[test]
fn a_dictionary_pair_loads_and_merges_another_process_words() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("custom-dictionary.sv.txt");
    let removed_file = craft_proof::removed_words_file(&path);
    assert_eq!(removed_file.file_name().unwrap(), "custom-dictionary.sv.removed.txt");
    let list = UserList::new("sv", Some(&path));

    assert_eq!(craft_proof::load_user_list(&list).unwrap_err().kind(), std::io::ErrorKind::NotFound);
    std::fs::write(&path, "alfa\nbeta\n").unwrap();
    craft_proof::load_user_list(&list).unwrap();
    assert!(craft_proof::removed_words_in(&list).is_empty(), "a missing removed-words file means none");
    std::fs::write(&removed_file, "gamma\n").unwrap();
    craft_proof::load_user_list(&list).unwrap();
    assert_eq!(craft_proof::added_words_in(&list), ["alfa", "beta"]);
    assert_eq!(craft_proof::removed_words_in(&list), ["gamma"]);

    // This process moves `beta` to the removed words while another one adds `delta`.
    assert!(craft_proof::mark_misspelled_in(&list, "beta"));
    std::fs::write(&path, "alfa\nbeta\ndelta\n").unwrap();
    craft_proof::save_user_list(&list).unwrap();
    let (added, removed) = (lines(&path), lines(&removed_file));
    assert!(added.contains(&"delta".to_string()) && added.contains(&"alfa".to_string()), "the other process's word is kept: {added:?}");
    assert!(!added.contains(&"beta".to_string()) && removed.contains(&"beta".to_string()) && removed.contains(&"gamma".to_string()));

    // A word another process put on both files is added, as a load reads it.
    std::fs::write(&path, format!("{}\nepsilon\n", added.join("\n"))).unwrap();
    std::fs::write(&removed_file, format!("{}\nepsilon\n", removed.join("\n"))).unwrap();
    craft_proof::save_user_list(&list).unwrap();
    assert!(craft_proof::added_words_in(&list).contains(&"epsilon".to_string()));
    assert!(!craft_proof::removed_words_in(&list).contains(&"epsilon".to_string()) && !lines(&removed_file).contains(&"epsilon".to_string()));

    // A reader of the main file alone (WordCraft's custom dictionary) sees added words only.
    let other = std::env::temp_dir().join(format!("proof-pair-reader-{}.txt", std::process::id()));
    std::fs::copy(&path, &other).unwrap();
    let before = craft_proof::user_dictionary();
    let loaded = craft_proof::load_user_dictionary(&other);
    assert!(!loaded.contains(&"beta".to_string()) && loaded.contains(&"delta".to_string()));
    for w in loaded.iter().filter(|w| !before.contains(w)) {
        craft_proof::remove_word(w);
    }
    let _ = std::fs::remove_file(other);

    // An oversized file is reported, not cut short, and the list keeps its words.
    std::fs::write(&removed_file, "x\n".repeat(600_000)).unwrap();
    assert_eq!(craft_proof::load_user_list(&list).unwrap_err().kind(), std::io::ErrorKind::InvalidData);
    assert!(craft_proof::added_words_in(&list).contains(&"delta".to_string()));
    assert!(craft_proof::drop_user_list(&list));
}

#[test]
fn a_word_taken_off_and_saved_comes_back_when_another_process_adds_it() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("custom-dictionary.txt");
    let word = "zqvcomesback".to_string();
    craft_proof::add_word(&word);
    craft_proof::save_user_dictionary(&path, &[]).unwrap();
    assert!(craft_proof::remove_word(&word));
    craft_proof::save_user_dictionary(&path, &[]).unwrap();
    assert!(!lines(&path).contains(&word), "the word taken off stays off the file");

    let mut other = lines(&path);
    other.push(word.clone());
    std::fs::write(&path, other.join("\n") + "\n").unwrap();
    craft_proof::save_user_dictionary(&path, &[]).unwrap();
    assert!(lines(&path).contains(&word), "another process's later addition is kept");
    assert!(craft_proof::user_dictionary().contains(&word));
    craft_proof::remove_word(&word);
}

/// Another process's lock: the lock file, open with the shared OS lock a live holder keeps.
fn hold_lock(path: &Path, text: &str) -> std::fs::File {
    let lock = craft_proof::lock_file(path);
    std::fs::write(&lock, text).unwrap();
    let holder = std::fs::File::open(&lock).unwrap();
    holder.try_lock_shared().unwrap();
    holder
}

#[test]
fn a_held_dictionary_lock_is_reported_and_kept() {
    let dir = tempfile::tempdir().unwrap();
    let ours = dir.path().join("custom-dictionary.txt");
    let theirs = dir.path().join("custom-dictionary.de.txt");
    assert!(!craft_proof::is_dictionary_read_only(&ours));

    assert_eq!(craft_proof::lock_dictionary(&ours, "Test App").unwrap(), LockOutcome::Locked);
    let lock = craft_proof::dictionary_lock(&ours).expect("the lock file exists");
    assert_eq!((lock.app.as_str(), lock.pid), ("Test-App", Some(std::process::id())));
    assert!(lock.since.is_some());
    assert_eq!(craft_proof::lock_dictionary(&ours, "Test App").unwrap(), LockOutcome::Locked, "taking our own lock again is fine");

    let held = "OtherApp 4242 2026-12-01T08:30:00Z\n";
    let holder = hold_lock(&theirs, held);
    let LockOutcome::HeldBy(other) = craft_proof::lock_dictionary(&theirs, "Test App").unwrap() else { panic!("another app holds it") };
    assert_eq!((other.app.as_str(), other.pid), ("OtherApp", Some(4242)));
    assert!(other.since.is_some_and(|t| t.timestamp() < chrono_now()), "its time is read back");
    assert!(!craft_proof::unlock_dictionary(&theirs).unwrap(), "another process's lock stays");
    assert_eq!(std::fs::read_to_string(craft_proof::lock_file(&theirs)).unwrap(), held);
    drop(holder);

    assert!(craft_proof::unlock_dictionary(&ours).unwrap());
    assert!(craft_proof::dictionary_lock(&ours).is_none());

    // A long app name still leaves a lock this process can take again and remove.
    let long_name = "\u{e9}".repeat(5000);
    assert_eq!(craft_proof::lock_dictionary(&ours, &long_name).unwrap(), LockOutcome::Locked);
    assert_eq!(craft_proof::lock_dictionary(&ours, &long_name).unwrap(), LockOutcome::Locked);
    assert!(craft_proof::dictionary_lock(&ours).is_some_and(|l| l.pid == Some(std::process::id()) && l.app.chars().count() < 5000));
    assert!(craft_proof::unlock_dictionary(&ours).unwrap());
    assert!(!craft_proof::lock_file(&ours).exists());

    // A lock file replaced by another process's is no longer ours: it is reported and kept.
    assert_eq!(craft_proof::lock_dictionary(&ours, "Test App").unwrap(), LockOutcome::Locked);
    std::fs::remove_file(craft_proof::lock_file(&ours)).unwrap();
    let holder = hold_lock(&ours, held);
    assert!(matches!(craft_proof::lock_dictionary(&ours, "Test App").unwrap(), LockOutcome::HeldBy(_)));
    assert!(!craft_proof::unlock_dictionary(&ours).unwrap());
    assert_eq!(std::fs::read_to_string(craft_proof::lock_file(&ours)).unwrap(), held);
    drop(holder);
}

#[test]
fn a_lock_file_nobody_holds_is_taken_over() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("custom-dictionary.txt");
    // What a crashed app leaves: the lock file, with no OS lock on it.
    std::fs::write(craft_proof::lock_file(&path), "CrashedApp 4242 2026-12-01T08:30:00Z and more text than this process writes\n").unwrap();
    assert_eq!(craft_proof::lock_dictionary(&path, "Test App").unwrap(), LockOutcome::Locked);
    let lock = craft_proof::dictionary_lock(&path).expect("the lock file exists");
    assert_eq!((lock.app.as_str(), lock.pid), ("Test-App", Some(std::process::id())), "the holder line is rewritten");

    // The lock taken over is held: the same file under another path name can't take it too.
    std::fs::create_dir(dir.path().join("sub")).unwrap();
    let other_path = dir.path().join("sub").join("..").join("custom-dictionary.txt");
    let LockOutcome::HeldBy(holder) = craft_proof::lock_dictionary(&other_path, "Other App").unwrap() else { panic!("one taker holds it") };
    assert_eq!(holder.app, "Test-App");
    assert!(!craft_proof::unlock_dictionary(&other_path).unwrap(), "a lock taken under another name stays");
    assert!(craft_proof::lock_file(&path).exists());

    assert!(craft_proof::unlock_dictionary(&path).unwrap());
    assert!(!craft_proof::lock_file(&path).exists());
}

fn chrono_now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

#[test]
fn libhyphen_files_read_their_charset_word_level_and_skip_keywords() {
    let breaks = |p: &Patterns, w: &str| p.points(&w.chars().collect::<Vec<_>>());
    let file = b"ISO8859-1\nLEFTHYPHENMIN 2\nz1z\nNEXTLEVEL\nNOHYPHEN -,'\n% a comment\n\xe41b\nss1/=s,1,2\n";
    let p = Patterns::from_libhyphen(file).unwrap();
    assert!(breaks(&p, "\u{e4}b\u{e4}b\u{e4}b").is_some_and(|b| b.contains(&3)), "the Latin-1 pattern after NEXTLEVEL breaks after \u{e4}");
    assert!(!breaks(&p, "zzzz").is_some_and(|b| !b.is_empty()), "compound-level patterns give no ordinary breaks");

    let refused = Patterns::from_libhyphen(b"EBCDIC-US\na1b\n").unwrap_err();
    assert!(refused.contains("EBCDIC-US"), "{refused}");
    for hostile in [&b""[..], b"UTF-8\n", b"UTF-8\nLEFTHYPHENMIN 2\nNEXTLEVEL\n", b"UTF-8\n\xff\xfe\n", &[b'a'; 4096][..]] {
        assert!(Patterns::from_libhyphen(hostile).is_err());
    }

    // A corrupt first line is refused without being copied whole into the error.
    let junk_line = [&[b'~'; 1000][..], b"\na1b\n"].concat();
    for hostile in [&[b'a'; 4096][..], &junk_line[..]] {
        let error = Patterns::from_libhyphen(hostile).unwrap_err();
        assert!(error.len() * 10 < hostile.len(), "{error}");
    }
    let name = "X-UNKNOWN-CHARACTER-SET-WITH-A-LONG-NAME-0123456789";
    let error = Patterns::from_libhyphen(format!("{name}\na1b\n").as_bytes()).unwrap_err();
    assert!(error.contains("X-UNKNOWN") && !error.contains(name), "{error}");
    let aff = [&b"SET "[..], &[b'Q'; 4096][..], &b"\n"[..]].concat();
    let error = craft_proof::hunspell::decode(&aff, b"1\nword\n").unwrap_err();
    assert!(error.len() * 10 < aff.len(), "{error}");
    let error = craft_proof::hunspell::decode(format!("SET {name}\n").as_bytes(), b"1\nword\n").unwrap_err();
    assert!(error.contains("X-UNKNOWN") && !error.contains(name), "{error}");
}

/// Shaped like LibreOffice's German `hyph_de_*.dic`: keyword lines, the compound level (word parts
/// with their boundaries, some nonstandard entries), `NEXTLEVEL`, then ordinary syllable patterns.
const GERMAN_SHAPED: &str = "UTF-8
LEFTHYPHENMIN 2
RIGHTHYPHENMIN 2
COMPOUNDLEFTHYPHENMIN 2
COMPOUNDRIGHTHYPHENMIN 2
.haus1t\u{fc}r
haus1
1t\u{fc}r.
.sonnen1schirm
sonnen1
1schirm
.garten1zaun
1zaun.
.schif1fahrt/ff=f,5,1
.bet1tuch/tt=t,4,1
NEXTLEVEL
LEFTHYPHENMIN 2
RIGHTHYPHENMIN 2
1ba
1ma
1na
1te
1to
m1m
n1n
1sch
";

#[test]
fn libhyphen_two_level_files_break_ordinary_words_with_the_word_level() {
    let p = Patterns::from_libhyphen(GERMAN_SHAPED.as_bytes()).unwrap();
    let breaks = |w: &str| p.points(&w.chars().collect::<Vec<_>>()).unwrap_or_default();
    let tomate = breaks("tomate");
    assert!(tomate.contains(&2) && tomate.contains(&4), "a word in no compound gets its syllable breaks: {tomate:?}");
    assert!(breaks("banane").contains(&2), "the word level after NEXTLEVEL is read");
    assert!(!breaks("haust\u{fc}r").contains(&4), "a compound-level boundary alone gives no ordinary break");
}

#[test]
fn folder_hyphenation_files_come_first_and_a_language_can_choose_its_dictionary() {
    let _lock = crate::packs_lock();
    let dir = tempfile::tempdir().unwrap();
    let swedish = ProofLang::from_tag(Some("sv-SE"));
    let word = "babababa";
    let before = craft_proof::hyphen::word_breaks_in(word, swedish).0;

    let hyph = dir.path().join("hyph_sv_SE.dic");
    std::fs::write(&hyph, "UTF-8\nLEFTHYPHENMIN 1\nb1a\n").unwrap();
    std::fs::write(dir.path().join("hyph_xx.dic"), "KOI8-U\n1a\n").unwrap();
    std::fs::write(dir.path().join("hyph_en_US.dic"), "UTF-8\nb1a\n").unwrap();
    std::fs::write(dir.path().join("sv_SE.aff"), "SET UTF-8\n").unwrap();
    std::fs::write(dir.path().join("sv_SE.dic"), "1\nbabababa\n").unwrap();
    std::fs::write(dir.path().join("sv.aff"), "SET KOI8-U\n").unwrap();
    std::fs::write(dir.path().join("sv.dic"), "1\nbabababa\n").unwrap();
    craft_proof::set_dictionaries_folder(Some(dir.path().to_path_buf()));

    let after = craft_proof::hyphen::word_breaks_in(word, swedish).0;
    assert!(after.contains(&3) && after != before, "the folder file's breaks are used: {before:?} then {after:?}");
    assert!(craft_proof::hyphen::installed_run_breaks(word, swedish).is_some_and(|b| b.contains(&3)));
    let limits = craft_proof::hyphen::Limits { min_word: 1, after_first: 1, before_last: 1, capitalized: true };
    let opportunities: Vec<usize> = craft_proof::hyphen::hyphen_opportunities_in(word, &limits, swedish).iter().map(|o| o.at).collect();
    assert_eq!(opportunities, craft_proof::hyphen::hyphen_points_in(word, &limits, swedish), "both hyphenation paths use the folder file");
    assert_eq!(craft_proof::hyphen::hyphenation_file(swedish).as_deref(), Some(hyph.as_path()));
    assert!(craft_proof::hyphen::hyphenation_file(ProofLang::En).is_none(), "English keeps its bundled hyphenation");
    let installed = craft_proof::hyphen::installed_hyphenation();
    assert!(installed.iter().any(|h| h.locale == "sv-se" && h.error.is_none()));
    assert!(installed.iter().any(|h| h.locale == "xx" && h.error.as_deref().is_some_and(|e| e.contains("KOI8-U"))));

    let candidates = craft_proof::dictionary_candidates(swedish);
    let spelling =
        candidates.iter().find(|c| c.kind == DictionaryKind::Spelling && c.source == DictionarySource::Folder).expect("the folder's sv_SE pair");
    let hyphenation =
        candidates.iter().find(|c| c.kind == DictionaryKind::Hyphenation && c.source == DictionarySource::Folder).expect("the folder's file");
    assert_eq!(hyphenation.file.as_deref(), Some(hyph.as_path()));

    // No choice keeps the automatic one; a wrong id is refused; a candidate can be chosen.
    craft_proof::prefer_dictionary(swedish, DictionaryKind::Hyphenation, None).unwrap();
    assert_eq!(craft_proof::hyphen::word_breaks_in(word, swedish).0, after);
    assert!(craft_proof::prefer_dictionary(swedish, DictionaryKind::Spelling, Some("no such dictionary")).is_err());
    craft_proof::prefer_dictionary(swedish, DictionaryKind::Spelling, Some(&spelling.id)).unwrap();
    assert_eq!(craft_proof::preferred_dictionary(swedish, DictionaryKind::Spelling).as_deref(), Some(spelling.id.as_str()));
    assert_eq!(craft_proof::pack_dictionary_file(swedish), spelling.file);
    // A chosen dictionary that can't be read leaves the automatic one in use.
    let unreadable = candidates.iter().find(|c| c.kind == DictionaryKind::Spelling && c.name == "sv").expect("the folder's sv pair");
    craft_proof::prefer_dictionary(swedish, DictionaryKind::Spelling, Some(&unreadable.id)).unwrap();
    assert_eq!(craft_proof::pack_dictionary_file(swedish), spelling.file, "the chosen KOI8-U pair can't be read");
    assert!(craft_proof::dictionary_load_error(swedish).is_some(), "why the chosen pair failed stays beside the fallback");
    craft_proof::prefer_dictionary(swedish, DictionaryKind::Hyphenation, Some(&hyphenation.id)).unwrap();
    assert_eq!(craft_proof::hyphen::word_breaks_in(word, swedish).0, after);
    craft_proof::prefer_dictionary(swedish, DictionaryKind::Spelling, None).unwrap();
    craft_proof::prefer_dictionary(swedish, DictionaryKind::Hyphenation, None).unwrap();
    assert!(craft_proof::preferred_dictionary(swedish, DictionaryKind::Spelling).is_none());
    assert_eq!(craft_proof::pack_dictionary_file(swedish), spelling.file);
    assert!(craft_proof::dictionary_load_error(swedish).is_none(), "a load that succeeds clears it");

    craft_proof::set_dictionaries_folder(None);
    assert_eq!(craft_proof::hyphen::word_breaks_in(word, swedish).0, before, "the folder's file goes with the folder");
}
