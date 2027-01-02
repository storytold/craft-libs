//! Tests for a folder with keychain entries of its own: a portable folder and the installed
//! applications never change each other's sign-in, and nobody is signed out by the update that
//! separates them. The keychain is [`Memory`] throughout, one for the whole computer.

use std::cell::{Cell, RefCell};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};

use crate::accounts::{self, Account, Accounts};
use crate::lock;
use crate::own_entries::{self, OwnEntries};
use crate::paths::{self, Probe};
use crate::service_tests::NotText;
use crate::store::{Memory, TokenStore};
use crate::{Adopted, Error, NewAccount, Secret, Shared, Store};

const SERVICE: &str = "https://craft.example.com";
const USER: &str = "sam";
const NOW: i64 = 1_760_000_000;

/// One computer: the installed applications' folder, a place for portable folders, and the keychain.
struct Computer {
    root: tempfile::TempDir,
    keychain: Memory,
}

impl Computer {
    fn new() -> Computer {
        Computer { root: tempfile::tempdir().unwrap(), keychain: Memory::new() }
    }

    fn installed_dir(&self) -> PathBuf {
        self.root.path().join("config").join(paths::DIR)
    }

    /// The portable folder on the drive with this name.
    fn portable_dir(&self, drive: &str) -> PathBuf {
        self.root.path().join(drive).join(paths::PORTABLE_DIR)
    }

    fn open(&self, dir: PathBuf) -> Store<Memory> {
        Store::at(Some(dir), self.keychain.clone())
    }

    fn installed(&self) -> Store<Memory> {
        self.open(self.installed_dir())
    }

    fn portable(&self) -> Store<Memory> {
        self.open(self.portable_dir("usb"))
    }

    /// A sign-in or a token refresh by a build from before folders had their own entries: the token
    /// goes under the handle alone, and the row moves to its next generation.
    fn earlier_build_signs_in(&self, dir: &Path, token: &str) -> Account {
        let path = paths::file(dir);
        let mut list = accounts::read(&path).unwrap();
        let id = accounts::handle(SERVICE, USER);
        let generation = list.get(&id).map(|a| a.generation + 1).or_else(|| list.tombstone_generation(&id).map(|g| g + 1)).unwrap_or(0);
        let account = Account {
            id: id.clone(),
            service: SERVICE.to_owned(),
            user: USER.to_owned(),
            added: NOW,
            last_used: NOW,
            generation,
            ..Account::default()
        };
        list.put(account.clone());
        accounts::write(&path, &list).unwrap();
        self.keychain.put(&id, &secret(token)).unwrap();
        account
    }
}

fn sam() -> NewAccount {
    NewAccount { service: SERVICE.to_owned(), user: USER.to_owned(), display: "Sam".to_owned(), ..NewAccount::default() }
}

fn secret(text: &str) -> Secret {
    Secret::new(text)
}

/// The token a store hands out, or `None` when nobody is signed in there.
fn token<S: TokenStore>(store: &Store<S>) -> Option<String> {
    match store.shared() {
        Shared::Session { token, .. } => Some(token.expose().to_owned()),
        Shared::None => None,
        Shared::Unreadable { why, .. } => panic!("expected a session or nobody, got: {why}"),
    }
}

fn some(token: &str) -> Option<String> {
    Some(token.to_owned())
}

// ---- which folders ----------------------------------------------------------

fn probe(named: Option<&Path>, config: &Path) -> Probe {
    let named = named.map(|dir| OsString::from(dir.as_os_str()));
    Probe {
        env: Box::new(move |name| (name == paths::ENV_VAR).then(|| named.clone()).flatten()),
        exe_dir: None,
        platform_config_dir: Some(config.to_path_buf()),
    }
}

#[test]
fn a_portable_folder_and_a_named_one_have_their_own_entries() {
    let config = Path::new("/home/a/.config");
    let platform = config.join(paths::DIR);
    let named = Path::new("/srv/suite");
    assert!(!paths::keeps_own_entries(&platform, &probe(None, config)));
    assert!(paths::keeps_own_entries(&Path::new("/usb").join(paths::PORTABLE_DIR), &probe(None, config)));
    assert!(paths::keeps_own_entries(named, &probe(Some(named), config)));
    assert!(!paths::keeps_own_entries(named, &probe(None, config)), "no rule names this folder");
    assert!(!paths::keeps_own_entries(&platform, &probe(Some(&platform), config)), "the variable names the platform's own folder");
}

#[cfg(unix)]
#[test]
fn a_link_to_the_platforms_folder_is_the_platforms_folder() {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir(root.path().join(paths::DIR)).unwrap();
    for name in ["link", paths::PORTABLE_DIR] {
        let link = root.path().join(name);
        std::os::unix::fs::symlink(root.path().join(paths::DIR), &link).unwrap();
        assert!(!paths::keeps_own_entries(&link, &probe(Some(&link), root.path())), "{name}");
    }
}

/// Nobody has signed in yet, so the folder is not there, and the variable names it through a link.
#[cfg(unix)]
#[test]
fn a_platform_folder_that_is_not_there_yet_is_recognized_through_a_link() {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir(root.path().join("config")).unwrap();
    std::os::unix::fs::symlink(root.path().join("config"), root.path().join("link")).unwrap();
    let named = root.path().join("link").join(paths::DIR);
    assert!(!paths::keeps_own_entries(&named, &probe(Some(&named), &root.path().join("config"))));
    let other = root.path().join("link").join("elsewhere");
    assert!(paths::keeps_own_entries(&other, &probe(Some(&other), &root.path().join("config"))));
}

/// The variable names the folder through a link and an application opens the folder itself, or the
/// reverse. The same goes for a link to a portable folder.
#[cfg(unix)]
#[test]
fn a_folder_and_a_link_to_it_are_one_folder() {
    let root = tempfile::tempdir().unwrap();
    let config = root.path().join("config");
    let (folder, link) = (root.path().join("suite"), root.path().join("suite-link"));
    std::fs::create_dir(&folder).unwrap();
    std::os::unix::fs::symlink(&folder, &link).unwrap();
    assert!(paths::keeps_own_entries(&folder, &probe(Some(&link), &config)));
    assert!(paths::keeps_own_entries(&link, &probe(Some(&folder), &config)));
    assert!(!paths::keeps_own_entries(root.path(), &probe(Some(&link), &config)), "another folder");

    let portable_link = root.path().join("portable-link");
    std::fs::create_dir(root.path().join(paths::PORTABLE_DIR)).unwrap();
    std::os::unix::fs::symlink(root.path().join(paths::PORTABLE_DIR), &portable_link).unwrap();
    assert!(paths::keeps_own_entries(&portable_link, &probe(None, &config)));
}

/// The variable holds a path relative to the current folder, and nobody has signed in yet, so the
/// folder it names is not there.
#[test]
fn a_relative_path_to_the_platforms_folder_is_the_platforms_folder() {
    let config = std::env::current_dir().unwrap();
    let relative = Path::new(paths::DIR);
    assert!(!relative.exists(), "the test needs a folder that is not there");
    assert!(!paths::keeps_own_entries(relative, &probe(Some(relative), &config)));
    let other = Path::new("elsewhere");
    assert!(paths::keeps_own_entries(other, &probe(Some(other), &config)));
    assert!(paths::keeps_own_entries(&config.join(other), &probe(Some(other), &config)), "the same folder, written in full");
}

/// The variable is set for one application only, and another one opens the same folder without it.
#[test]
fn a_folder_with_its_own_entries_keeps_them_however_it_is_opened() {
    let computer = Computer::new();
    let dir = computer.root.path().join("suite");
    let config = computer.root.path().join("config");
    let named = Store::with_probe(Some(dir.clone()), computer.keychain.clone(), &probe(Some(&dir), &config));
    let account = named.sign_in(&sam(), &secret("named"), NOW).unwrap();
    assert!(!computer.keychain.has(&account.id));

    let plain = computer.open(dir);
    assert_eq!(token(&plain), some("named"));
    plain.update_token(&account.id, account.generation, &secret("refreshed"), NOW + 1).unwrap();
    assert_eq!(token(&named), some("refreshed"));
}

// ---- the two never change each other -----------------------------------------

#[test]
fn the_same_account_in_both_places_keeps_a_token_in_each() {
    let computer = Computer::new();
    let (installed, portable) = (computer.installed(), computer.portable());
    installed.sign_in(&sam(), &secret("installed"), NOW).unwrap();
    assert_eq!(token(&portable), None);

    let there = portable.sign_in(&sam(), &secret("portable"), NOW + 1).unwrap();
    portable.update_token(&there.id, there.generation, &secret("portable-2"), NOW + 2).unwrap();
    assert_eq!(token(&installed), some("installed"));
    assert_eq!(token(&portable), some("portable-2"));
}

#[test]
fn signing_out_in_one_place_leaves_the_other_signed_in() {
    for portable_first in [true, false] {
        let computer = Computer::new();
        let (installed, portable) = (computer.installed(), computer.portable());
        let id = installed.sign_in(&sam(), &secret("installed"), NOW).unwrap().id;
        portable.sign_in(&sam(), &secret("portable"), NOW).unwrap();

        let (out, stays, left) = if portable_first { (&portable, &installed, "installed") } else { (&installed, &portable, "portable") };
        out.discard(&id).unwrap();
        assert_eq!(token(out), None, "portable first: {portable_first}");
        assert_eq!(token(stays), some(left), "portable first: {portable_first}");
        assert_eq!(computer.keychain.count(), 1, "portable first: {portable_first}");

        stays.forget(&id).unwrap();
        assert_eq!(token(stays), None, "portable first: {portable_first}");
        assert_eq!(computer.keychain.count(), 0, "portable first: {portable_first}");
    }
}

#[test]
fn the_applications_of_one_portable_folder_share_its_sign_in() {
    let computer = Computer::new();
    let (one, other) = (computer.portable(), computer.portable());
    let account = one.sign_in(&sam(), &secret("shared"), NOW).unwrap();
    assert_eq!(token(&other), some("shared"));
    assert!(other.has_token(&account.id).unwrap());
    other.discard(&account.id).unwrap();
    assert_eq!(token(&one), None);
    assert!(!one.has_token(&account.id).unwrap());
    assert_eq!(computer.keychain.count(), 0);
}

#[test]
fn a_portable_folder_that_moves_stays_signed_in_and_apart_from_another_one() {
    let computer = Computer::new();
    computer.portable().sign_in(&sam(), &secret("first"), NOW).unwrap();
    std::fs::rename(computer.root.path().join("usb"), computer.root.path().join("other-letter")).unwrap();
    // Another portable folder takes the place of the first.
    computer.portable().sign_in(&sam(), &secret("second"), NOW).unwrap();
    assert_eq!(token(&computer.open(computer.portable_dir("other-letter"))), some("first"));
    assert_eq!(token(&computer.portable()), some("second"));
}

// ---- sign-ins from before ----------------------------------------------------

#[test]
fn the_update_signs_nobody_out() {
    let computer = Computer::new();
    let id = computer.earlier_build_signs_in(&computer.installed_dir(), "earlier").id;
    computer.earlier_build_signs_in(&computer.portable_dir("usb"), "earlier");
    let (installed, portable) = (computer.installed(), computer.portable());
    assert!(portable.has_token(&id).unwrap());
    assert_eq!(token(&portable), some("earlier"));
    assert_eq!(token(&installed), some("earlier"));

    // The first use moved the portable folder to its own entry.
    installed.discard(&id).unwrap();
    assert!(!computer.keychain.has(&id));
    assert_eq!(token(&portable), some("earlier"));
    assert!(portable.has_token(&id).unwrap());
}

/// Each way out of the portable folder, before anything there has read the earlier entry.
#[test]
fn leaving_an_earlier_sign_in_leaves_the_installed_applications_signed_in() {
    let ways: [fn(&Store<Memory>, &Account); 5] = [
        |store, account| {
            store.forget(&account.id).unwrap();
            store.discard(&account.id).unwrap();
        },
        |store, account| store.discard(&account.id).unwrap(),
        |store, account| store.forget(&account.id).unwrap(),
        |store, account| {
            store.update_token(&account.id, account.generation, &secret("new"), NOW).unwrap();
            store.discard(&account.id).unwrap();
        },
        |store, account| {
            store.sign_in(&sam(), &secret("new"), NOW).unwrap();
            store.forget(&account.id).unwrap();
        },
    ];
    for (way, leave) in ways.into_iter().enumerate() {
        let computer = Computer::new();
        computer.earlier_build_signs_in(&computer.installed_dir(), "earlier");
        let account = computer.earlier_build_signs_in(&computer.portable_dir("usb"), "earlier");
        let portable = computer.portable();
        leave(&portable, &account);
        assert_eq!(token(&portable), None, "way {way}");
        assert!(!portable.has_token(&account.id).unwrap(), "way {way}");
        assert_eq!(token(&computer.installed()), some("earlier"), "way {way}");

        let account = portable.sign_in(&sam(), &secret("again"), NOW).unwrap();
        assert!(portable.has_token(&account.id).unwrap(), "way {way}");
        assert_eq!(token(&portable), some("again"), "way {way}");
        portable.discard(&account.id).unwrap();
        assert_eq!(computer.keychain.count(), 1, "way {way}: only the earlier entry stays");
    }
}

/// The folder is on a stick that is used on two computers, and a third one has never seen it.
#[test]
fn each_computer_copies_its_own_earlier_token() {
    let computer = Computer::new();
    let dir = computer.portable_dir("usb");
    let id = computer.earlier_build_signs_in(&dir, "here").id;
    let on = |keychain: &Memory| Store::at(Some(dir.clone()), keychain.clone());
    let (there, never) = (Memory::new(), Memory::new());
    there.put(&id, &secret("there")).unwrap();

    assert_eq!(token(&on(&never)), None);
    let here = computer.portable();
    assert_eq!(token(&here), some("here"));
    let account = here.accounts().unwrap().get(&id).cloned().unwrap();
    here.update_token(&id, account.generation, &secret("here-2"), NOW).unwrap();
    assert!(on(&there).has_token(&id).unwrap());
    assert_eq!(token(&on(&there)), some("there"));
    assert_eq!(token(&here), some("here-2"));
    here.forget(&id).unwrap();
    assert_eq!(token(&on(&there)), some("there"), "forgetting is for one computer");
}

/// The person signed out of the folder on one computer and in again. The other computer has no token
/// for the new sign-in, and the installed applications' one there is not the folder's.
#[test]
fn a_new_sign_in_on_one_computer_takes_nothing_from_another() {
    let computer = Computer::new();
    let dir = computer.portable_dir("usb");
    let id = computer.earlier_build_signs_in(&dir, "here").id;
    let here = computer.portable();
    assert_eq!(token(&here), some("here"));
    here.discard(&id).unwrap();
    here.sign_in(&sam(), &secret("new"), NOW).unwrap();

    let there = Memory::new();
    there.put(&id, &secret("installed there")).unwrap();
    let store = Store::at(Some(dir), there);
    assert_eq!(token(&store), None);
    assert!(!store.has_token(&id).unwrap());
}

/// One computer notes that it has no token, and then the person signs out and in again on another.
#[test]
fn the_note_that_there_is_no_token_is_never_a_token() {
    let computer = Computer::new();
    let dir = computer.portable_dir("usb");
    let id = computer.earlier_build_signs_in(&dir, "here").id;
    let there = Store::at(Some(dir), Memory::new());
    assert_eq!(token(&there), None);
    let here = computer.portable();
    here.discard(&id).unwrap();
    here.sign_in(&sam(), &secret("new"), NOW).unwrap();
    assert_eq!(token(&there), None);
    assert!(!there.has_token(&id).unwrap());
}

/// The keychain refuses at the start of a sign-out, or in the middle of one.
#[test]
fn a_sign_out_that_fails_changes_every_computer_or_none() {
    for puts in [false, true] {
        let computer = Computer::new();
        let dir = computer.portable_dir("usb");
        let id = computer.earlier_build_signs_in(&dir, "earlier").id;
        let there = Memory::new();
        there.put(&id, &secret("there")).unwrap();
        let portable = computer.portable();
        assert_eq!(token(&portable), some("earlier"), "puts: {puts}");

        let refusing = Store::at(Some(dir.clone()), Refusing { tokens: computer.keychain.clone(), puts });
        assert!(matches!(refusing.discard(&id), Err(Error::Keychain(_))), "puts: {puts}");
        assert_eq!(token(&portable), (!puts).then(|| "earlier".to_owned()), "puts: {puts}");
        assert_eq!(token(&Store::at(Some(dir), there)), (!puts).then(|| "there".to_owned()), "puts: {puts}");

        portable.discard(&id).unwrap();
        assert_eq!(computer.keychain.count(), 1, "puts: {puts}: only the earlier entry stays");
    }
}

/// A keychain that, once it has removed an entry, puts a folder in the place of the account list, so
/// that the list cannot be written again. It keeps the list as it was then.
struct ListLost {
    tokens: Memory,
    path: PathBuf,
    list: RefCell<Vec<u8>>,
}

impl TokenStore for ListLost {
    fn available(&self) -> Result<(), String> {
        self.tokens.available()
    }
    fn get(&self, handle: &str) -> Result<Option<Secret>, String> {
        self.tokens.get(handle)
    }
    fn put(&self, handle: &str, token: &Secret) -> Result<(), String> {
        self.tokens.put(handle, token)
    }
    fn remove(&self, handle: &str) -> Result<(), String> {
        self.tokens.remove(handle)?;
        *self.list.borrow_mut() = std::fs::read(&self.path).unwrap();
        std::fs::remove_file(&self.path).unwrap();
        std::fs::create_dir(&self.path).unwrap();
        std::fs::write(self.path.join("in the way"), b"").unwrap();
        Ok(())
    }
}

/// The list as it is after the token is removed is also what an application that ends there leaves.
#[test]
fn a_refresh_does_not_undo_a_sign_out_that_could_not_write_the_list() {
    for (place, earlier) in [("installed", false), ("usb", false), ("usb", true)] {
        let computer = Computer::new();
        let dir = if place == "installed" { computer.installed_dir() } else { computer.portable_dir(place) };
        let store = computer.open(dir.clone());
        let account =
            if earlier { computer.earlier_build_signs_in(&dir, "a-session") } else { store.sign_in(&sam(), &secret("a-session"), NOW).unwrap() };
        assert_eq!(token(&store), some("a-session"), "{place}, earlier: {earlier}");
        cut_short_a_sign_out(&computer, &dir, &account.id);
        assert_eq!(token(&store), None, "{place}, earlier: {earlier}");

        // A build that does not look at the tombstone of a listed account compares only this number.
        let left = accounts::read(&store.path().unwrap()).unwrap().accounts[0].generation;
        assert_eq!(left, account.generation + 1, "{place}, earlier: {earlier}");
        assert_eq!(store.accounts().unwrap().accounts[0].generation, account.generation, "{place}, earlier: {earlier}: what a caller reads");
        // A refresh with the number in the file is refused too.
        for generation in [account.generation, left] {
            let refreshed = store.update_token(&account.id, generation, &secret("refreshed"), NOW + 10);
            assert!(matches!(refreshed, Err(Error::StaleGeneration { .. })), "{place}, earlier: {earlier}: {refreshed:?}");
        }
        assert_eq!(token(&store), None, "{place}, earlier: {earlier}: the refresh stored nothing");

        store.discard(&account.id).unwrap();
        assert!(store.accounts().unwrap().accounts.is_empty(), "{place}, earlier: {earlier}: the next sign-out removes the row");
    }
}

/// The list is full, so a refresh of the account is refused for its size. The other account then goes,
/// and there is room for one.
#[test]
fn room_in_a_full_list_does_not_let_a_refresh_undo_a_sign_out_that_was_cut_short() {
    let computer = Computer::new();
    let store = computer.installed();
    // Long enough that the list fits with its line breaks once this row is gone.
    let long = NewAccount { display: "Sam".repeat(100), ..sam() };
    let account = store.sign_in(&long, &secret("a-session"), NOW).unwrap();
    let lee = NewAccount { user: "lee".to_owned(), ..sam() };
    let lee = store.sign_in(&lee, &secret("lee"), NOW + 1).unwrap().id;
    let full = fill_the_list(&store, 0);
    assert_eq!(full.accounts[0].id, lee, "the other account takes the room");
    cut_short_a_sign_out(&computer, &computer.installed_dir(), &account.id);

    store.discard(&lee).unwrap();
    let refreshed = store.update_token(&account.id, account.generation, &secret("refreshed"), NOW + 10);
    assert!(matches!(refreshed, Err(Error::StaleGeneration { .. })), "{refreshed:?}");
    assert_eq!(computer.keychain.count(), 0, "the refresh stored nothing");

    // The row was left without its details, and the file has a name.
    let file = session_file(&computer);
    let adopted = crate::migrate::adopt(&store, &file, NOW + 20);
    let Ok(Adopted::Taken(again)) = adopted else { panic!("expected the session to be taken over, got {adopted:?}") };
    assert_eq!((again.display.as_str(), again.added), (USER, NOW + 20));
}

/// Signs the account out with a [`ListLost`] keychain, and puts the list back as it was then.
fn cut_short_a_sign_out(computer: &Computer, dir: &Path, id: &str) {
    let path = paths::file(dir);
    let store = Store::at(Some(dir.to_path_buf()), ListLost { tokens: computer.keychain.clone(), path: path.clone(), list: RefCell::default() });
    let result = store.discard(id);
    assert!(matches!(result, Err(Error::Io(_))), "{result:?}");
    std::fs::remove_dir_all(&path).unwrap();
    std::fs::write(&path, &*store.tokens.list.borrow()).unwrap();
}

#[test]
fn a_sign_in_or_a_session_file_works_after_a_sign_out_that_was_cut_short() {
    for from_file in [false, true] {
        let computer = Computer::new();
        let store = computer.installed();
        let first = store.sign_in(&sam(), &secret("first"), NOW).unwrap();
        cut_short_a_sign_out(&computer, &computer.installed_dir(), &first.id);

        let again = if from_file {
            let file = session_file(&computer);
            match crate::migrate::adopt(&store, &file, NOW + 10).unwrap() {
                Adopted::Taken(account) => account,
                other => panic!("expected the session to be taken over, got {other:?}"),
            }
        } else {
            store.sign_in(&sam(), &secret("again"), NOW + 10).unwrap()
        };
        assert_eq!(token(&store), some(if from_file { "from-file" } else { "again" }));
        assert_eq!(again.generation, first.generation + 2, "one for the tombstone and one for the sign-in");
        store.update_token(&again.id, again.generation, &secret("refreshed"), NOW + 20).unwrap();
        assert_eq!(token(&store), some("refreshed"), "from a file: {from_file}");
    }
}

#[test]
fn a_session_file_for_a_row_a_sign_out_left_does_not_change_the_account_in_use() {
    let computer = Computer::new();
    let store = computer.installed();
    let id = store.sign_in(&sam(), &secret("first"), NOW).unwrap().id;
    let lee = NewAccount { user: "lee".to_owned(), ..sam() };
    store.sign_in(&lee, &secret("lee"), NOW + 1).unwrap();
    cut_short_a_sign_out(&computer, &computer.installed_dir(), &id);

    let file = session_file(&computer);
    assert!(matches!(crate::migrate::adopt(&store, &file, NOW + 10), Ok(Adopted::Taken(account)) if account.display == "Sam"));
    assert_eq!(token(&store), some("lee"));
    store.set_active(&id).unwrap();
    assert_eq!(token(&store), some("from-file"));
}

#[test]
fn a_session_file_does_not_replace_a_sign_in_that_lands_after_a_cut_short_sign_out() {
    let computer = Computer::new();
    let store = computer.installed();
    let id = store.sign_in(&sam(), &secret("first"), NOW).unwrap().id;
    cut_short_a_sign_out(&computer, &computer.installed_dir(), &id);

    let file = session_file(&computer);
    let adopting = computer.installed();
    let gate = adopting.arm_race_hook();
    let session = file.clone();
    let adopt = std::thread::spawn(move || crate::migrate::adopt(&adopting, &session, NOW + 10));
    gate.arrived.recv().unwrap();
    store.sign_in(&sam(), &secret("newer"), NOW + 5).unwrap();
    gate.go.send(()).unwrap();
    let adopted = adopt.join().unwrap();
    assert!(matches!(adopted, Err(Error::StaleGeneration { .. })), "{adopted:?}");
    assert_eq!(token(&store), some("newer"));
    assert!(file.exists(), "the next start looks at it again");
}

/// Another application signs the account in, or in and out again, after the start of a session file's
/// sign-in and before it takes the lock. The account has been signed out before, or was never there.
#[test]
fn a_session_file_does_not_undo_a_change_to_an_account_with_no_row() {
    for (signed_out_before, signs_out) in [(false, false), (false, true), (true, false), (true, true)] {
        let shown = format!("signed out before: {signed_out_before}, signs out: {signs_out}");
        let computer = Computer::new();
        let store = computer.installed();
        if signed_out_before {
            let id = store.sign_in(&sam(), &secret("first"), NOW).unwrap().id;
            store.discard(&id).unwrap();
        }

        let file = session_file(&computer);
        let adopting = computer.installed();
        let gate = adopting.arm_race_hook();
        let session = file.clone();
        let adopt = std::thread::spawn(move || crate::migrate::adopt(&adopting, &session, NOW + 10));
        gate.arrived.recv().unwrap();
        let id = store.sign_in(&sam(), &secret("newer"), NOW + 5).unwrap().id;
        if signs_out {
            store.discard(&id).unwrap();
        }
        gate.go.send(()).unwrap();
        let adopted = adopt.join().unwrap();
        assert!(matches!(adopted, Err(Error::StaleGeneration { .. })), "{shown}: {adopted:?}");
        assert_eq!(token(&store), (!signs_out).then(|| "newer".to_owned()), "{shown}");
        assert!(file.exists(), "{shown}");
    }
}

/// The sign-out ends while the keychain is asked about the account: one that was on the list, or one
/// that was signed in only after the list was read.
#[test]
fn a_session_file_does_not_undo_a_sign_out_that_ends_while_the_keychain_is_read() {
    for listed in [true, false] {
        let computer = Computer::new();
        let file = session_file(&computer);
        let entry = accounts::handle(SERVICE, USER);
        if listed {
            computer.installed().sign_in(&sam(), &secret("a-session"), NOW).unwrap();
        } else {
            computer.keychain.put(&entry, &secret("no row")).unwrap();
        }
        let meanwhile = || {
            let store = computer.installed();
            let account = store.sign_in(&sam(), &secret("newer"), NOW + 1).unwrap();
            store.discard(&account.id).unwrap();
        };
        let tokens = DuringRead { tokens: computer.keychain.clone(), entry, reads: Cell::new(0), meanwhile: Box::new(meanwhile) };
        let store = Store::at(Some(computer.installed_dir()), tokens);
        let adopted = crate::migrate::adopt(&store, &file, NOW + 10);
        assert!(matches!(adopted, Err(Error::StaleGeneration { .. })), "listed: {listed}: {adopted:?}");
        assert_eq!(token(&computer.installed()), None, "listed: {listed}");
        assert_eq!(computer.keychain.count(), 0, "listed: {listed}");
        assert!(file.exists(), "listed: {listed}");
    }
}

/// The sign-out removes the token after the keychain has said that it is there, and ends before the row
/// is off the list. The file then holds the only session.
#[test]
fn a_session_file_stays_when_a_sign_out_is_cut_short_after_the_keychain_was_read() {
    let computer = Computer::new();
    let dir = computer.installed_dir();
    let id = computer.installed().sign_in(&sam(), &secret("a-session"), NOW).unwrap().id;
    let file = session_file(&computer);
    let meanwhile = || cut_short_a_sign_out(&computer, &dir, &id);
    let tokens = DuringRead { tokens: computer.keychain.clone(), entry: id.clone(), reads: Cell::new(0), meanwhile: Box::new(meanwhile) };
    let store = Store::at(Some(dir.clone()), tokens);
    let adopted = crate::migrate::adopt(&store, &file, NOW + 10);
    assert!(matches!(adopted, Err(Error::StaleGeneration { .. })), "{adopted:?}");
    assert!(file.exists(), "the next start looks at it again");

    assert!(matches!(crate::migrate::adopt(&store, &file, NOW + 20), Ok(Adopted::Taken(_))));
    assert_eq!(token(&store), some("from-file"));
    assert!(!file.exists());
}

/// Another application clears the token after the keychain has said that it is there. The file then holds
/// the only session.
#[test]
fn a_session_file_stays_when_the_token_is_forgotten_after_the_keychain_was_read() {
    let computer = Computer::new();
    let id = computer.installed().sign_in(&sam(), &secret("a-session"), NOW).unwrap().id;
    let file = session_file(&computer);
    let meanwhile = || computer.installed().forget(&id).unwrap();
    let tokens = DuringRead { tokens: computer.keychain.clone(), entry: id.clone(), reads: Cell::new(0), meanwhile: Box::new(meanwhile) };
    let store = Store::at(Some(computer.installed_dir()), tokens);
    let adopted = crate::migrate::adopt(&store, &file, NOW + 10);
    assert!(matches!(adopted, Err(Error::StaleGeneration { .. })), "{adopted:?}");
    assert!(file.exists(), "the next start looks at it again");
}

/// The application ended before it removed the token. The one in the file can be older.
#[test]
fn a_session_file_does_not_replace_a_token_a_sign_out_did_not_get_to() {
    let computer = Computer::new();
    let store = computer.installed();
    let account = store.sign_in(&sam(), &secret("a-session"), NOW).unwrap();
    let mut list = store.accounts().unwrap();
    list.bury(&account.id, account.generation).unwrap();
    accounts::write(&store.path().unwrap(), &list).unwrap();

    let file = session_file(&computer);
    assert_eq!(crate::migrate::adopt(&store, &file, NOW + 10).unwrap(), Adopted::Taken(account));
    assert_eq!(token(&store), some("a-session"));
    assert!(!file.exists());
}

/// A keychain that, asked to remove an entry, lets a refresh start, and refuses once the refresh has
/// read the list.
struct RefusesDuringRefresh {
    tokens: Memory,
    start: Sender<()>,
    arrived: Receiver<()>,
}

impl TokenStore for RefusesDuringRefresh {
    fn available(&self) -> Result<(), String> {
        self.tokens.available()
    }
    fn get(&self, handle: &str) -> Result<Option<Secret>, String> {
        self.tokens.get(handle)
    }
    fn put(&self, handle: &str, token: &Secret) -> Result<(), String> {
        self.tokens.put(handle, token)
    }
    fn remove(&self, _: &str) -> Result<(), String> {
        self.start.send(()).unwrap();
        // An error here is a refresh that ended before it asked for the lock. Its result says why.
        let _ = self.arrived.recv();
        Err("the keychain refuses".to_owned())
    }
}

/// A list that is `full` has no room for the tombstone beside the whole row, and none for the refresh
/// either. The refresh is then refused for the size, and not for the generation.
#[test]
fn a_refresh_that_starts_during_a_refused_sign_out_is_stored() {
    for full in [false, true] {
        let computer = Computer::new();
        let store = computer.installed();
        let account = store.sign_in(&sam(), &secret("a-session"), NOW).unwrap();
        if full {
            fill_the_list(&store, account.generation);
        }

        let refreshing = computer.installed();
        let gate = refreshing.arm_race_hook();
        let (start, started) = channel();
        let refresh = std::thread::spawn(move || {
            started.recv().unwrap();
            let listed = refreshing.accounts().unwrap().accounts[0].generation;
            let Shared::Session { account, .. } = refreshing.shared() else { panic!("the token is still there") };
            let refreshed = refreshing.update_token(&account.id, account.generation, &secret("refreshed"), NOW + 10);
            (listed, account.generation, refreshed)
        });
        let refusing =
            Store::at(Some(computer.installed_dir()), RefusesDuringRefresh { tokens: computer.keychain.clone(), start, arrived: gate.arrived });
        assert!(matches!(refusing.discard(&account.id), Err(Error::Keychain(_))), "full: {full}");
        let _ = gate.go.send(());
        let (listed, shared, refreshed) = refresh.join().unwrap();
        assert_eq!((listed, shared), (account.generation, account.generation), "full: {full}: the generation the list goes back to");
        if full {
            assert!(matches!(refreshed, Err(Error::Malformed(_))), "{refreshed:?}");
        } else {
            assert_eq!(refreshed.map(|account| account.generation), Ok(account.generation + 1));
            assert_eq!(token(&store), some("refreshed"));
        }
    }
}

/// The person is still signed in then, so the refresh that is under way has to be stored.
#[test]
fn a_sign_out_the_keychain_refuses_leaves_the_account_and_its_refresh_as_they_were() {
    for dir in ["installed", "usb"] {
        let computer = Computer::new();
        let dir = if dir == "installed" { computer.installed_dir() } else { computer.portable_dir(dir) };
        let store = computer.open(dir.clone());
        let account = store.sign_in(&sam(), &secret("a-session"), NOW).unwrap();
        let before = store.accounts().unwrap();

        let refusing = Store::at(Some(dir), Refusing { tokens: computer.keychain.clone(), puts: true });
        assert!(matches!(refusing.discard(&account.id), Err(Error::Keychain(_))));
        assert_eq!(store.accounts().unwrap(), before);
        assert!(matches!(refusing.forget(&account.id), Err(Error::Keychain(_))));
        assert_eq!(store.accounts().unwrap(), before, "after a refused forget");
        store.update_token(&account.id, account.generation, &secret("refreshed"), NOW + 10).unwrap();
        assert_eq!(token(&store), some("refreshed"));
    }
}

/// The refresh has passed its check before the lock when the token is cleared.
#[test]
fn a_refresh_does_not_store_its_token_after_the_account_is_forgotten() {
    for (place, earlier) in [("installed", false), ("usb", false), ("usb", true)] {
        let computer = Computer::new();
        let dir = if place == "installed" { computer.installed_dir() } else { computer.portable_dir(place) };
        let store = computer.open(dir.clone());
        let account =
            if earlier { computer.earlier_build_signs_in(&dir, "a-session") } else { store.sign_in(&sam(), &secret("a-session"), NOW).unwrap() };

        let refreshing = computer.open(dir);
        let gate = refreshing.arm_race_hook();
        let under_way = account.clone();
        let refresh = std::thread::spawn(move || refreshing.update_token(&under_way.id, under_way.generation, &secret("refreshed"), NOW + 10));
        gate.arrived.recv().unwrap();
        store.forget(&account.id).unwrap();
        gate.go.send(()).unwrap();
        let refreshed = refresh.join().unwrap();
        let current = account.generation + 1;
        assert_eq!(refreshed, Err(Error::StaleGeneration { id: account.id.clone(), expected: account.generation, current }), "{place}, {earlier}");
        assert_eq!(token(&store), None, "{place}, earlier: {earlier}");

        // The rest of the row stays, and no removal of it is on the list. The folder can be in use on
        // another computer, where the account still has its token and its refreshes.
        let list = store.accounts().unwrap();
        assert_eq!(list.accounts, [Account { generation: current, ..account.clone() }], "{place}, earlier: {earlier}");
        assert!(list.tombstones.is_empty(), "{place}, earlier: {earlier}");
        store.update_token(&account.id, current, &secret("elsewhere"), NOW + 20).unwrap();
    }
}

/// The list as it is after the token is cleared is also what an application that ends there leaves.
#[test]
fn a_refresh_is_stale_when_forgetting_the_account_is_cut_short() {
    let computer = Computer::new();
    let dir = computer.installed_dir();
    let store = computer.installed();
    let account = store.sign_in(&sam(), &secret("a-session"), NOW).unwrap();
    let path = paths::file(&dir);
    let losing = Store::at(Some(dir), ListLost { tokens: computer.keychain.clone(), path: path.clone(), list: RefCell::default() });
    losing.forget(&account.id).unwrap();
    std::fs::remove_dir_all(&path).unwrap();
    std::fs::write(&path, &*losing.tokens.list.borrow()).unwrap();

    let refreshed = store.update_token(&account.id, account.generation, &secret("refreshed"), NOW + 10);
    assert!(matches!(refreshed, Err(Error::StaleGeneration { .. })), "{refreshed:?}");
    assert_eq!(computer.keychain.count(), 0);

    // The next call finishes it. Neither number the list had before is good for a refresh.
    let left = accounts::read(&path).unwrap().accounts[0].generation;
    store.forget(&account.id).unwrap();
    let list = store.accounts().unwrap();
    assert!(list.tombstones.is_empty());
    assert_eq!(list.accounts[0].generation, left + 1);
    for generation in [account.generation, left] {
        let refreshed = store.update_token(&account.id, generation, &secret("refreshed"), NOW + 10);
        assert!(matches!(refreshed, Err(Error::StaleGeneration { .. })), "{refreshed:?}");
    }
    store.update_token(&account.id, left + 1, &secret("elsewhere"), NOW + 20).unwrap();
}

/// The lock file is there already, so the lock is taken. The list can be read and no file can be added
/// to the folder.
#[cfg(unix)]
#[test]
fn forgetting_says_so_when_a_refresh_can_still_store_its_token() {
    use std::os::unix::fs::PermissionsExt;
    let computer = Computer::new();
    let store = computer.installed();
    let id = store.sign_in(&sam(), &secret("a-session"), NOW).unwrap().id;
    let set_mode = |mode| std::fs::set_permissions(computer.installed_dir(), std::fs::Permissions::from_mode(mode)).unwrap();
    set_mode(0o555);
    if std::fs::write(computer.installed_dir().join("probe"), b"").is_ok() {
        set_mode(0o755);
        eprintln!("SKIPPED: root can write in a folder whatever its mode is");
        return;
    }
    let forgotten = store.forget(&id);
    set_mode(0o755);
    assert!(matches!(forgotten, Err(Error::Io(_))), "{forgotten:?}");
    assert_eq!(computer.keychain.count(), 0, "the entry is cleared all the same");
}

/// The generation after 9 takes one more byte, which the list has no room for. The row then goes without
/// the details a sign-in fills in again. It keeps its last use, which can decide the account in use.
#[test]
fn an_account_of_a_full_list_can_be_forgotten() {
    for generation in [0, 9] {
        let computer = Computer::new();
        let store = computer.installed();
        let id = store.sign_in(&sam(), &secret("a-session"), NOW).unwrap().id;
        let full = fill_the_list(&store, generation);
        store.forget(&id).unwrap();
        assert_eq!(computer.keychain.count(), 0, "generation {generation}");

        let left = store.accounts().unwrap();
        let row = full.accounts[0].clone();
        let expected = if generation == 0 {
            Account { generation: 1, ..row }
        } else {
            Account { generation: 10, id: row.id, service: row.service, user: row.user, last_used: NOW, ..Account::default() }
        };
        assert_eq!(left.accounts, [expected], "generation {generation}");
        assert!(left.tombstones.is_empty(), "generation {generation}");
        let refreshed = store.update_token(&id, generation, &secret("refreshed"), NOW + 10);
        assert!(matches!(refreshed, Err(Error::StaleGeneration { .. })), "generation {generation}: {refreshed:?}");

        let again = store.sign_in(&sam(), &secret("another-session"), NOW + 20).unwrap();
        assert_eq!(again.added, if generation == 0 { NOW } else { NOW + 20 }, "generation {generation}");
    }
}

/// An earlier build wrote the list, without the account in use at each service. There is room for the
/// tombstone and not for those. A long name would make room for them, and stays.
#[test]
fn an_account_of_a_full_list_from_an_earlier_build_can_be_forgotten() {
    for display in ["", "Sam ".repeat(100).as_str()] {
        let computer = Computer::new();
        let store = computer.installed();
        let id = store.sign_in(&sam(), &secret("a-session"), NOW).unwrap().id;
        let mut list = store.accounts().unwrap();
        list.active_by_service.clear();
        list.accounts[0].display = display.to_owned();
        list.accounts[0].email = None;
        let other = "https://pictures.example.com";
        list.accounts.push(Account { id: accounts::handle(other, "pat"), service: other.to_owned(), user: "pat".to_owned(), ..Account::default() });
        let room = usize::try_from(accounts::MAX_BYTES).unwrap() - serde_json::to_vec(&list).unwrap().len();
        list.accounts[1].display = "x".repeat(room);
        std::fs::write(store.path().unwrap(), serde_json::to_vec(&list).unwrap()).unwrap();

        store.forget(&id).unwrap();
        assert_eq!(computer.keychain.count(), 0);
        list.accounts[0].generation += 1;
        assert!(store.accounts().unwrap() == list, "the next generation, the name of {} bytes and no tombstone", display.len());
    }
}

/// The row of an account at generation 9, without a name and an address.
fn plain_row(account: Account) -> Account {
    let Account { id, service, user, .. } = account;
    Account { id, service, user, added: NOW, last_used: NOW, generation: 9, ..Account::default() }
}

/// Writes these rows and one more as another program can, without all the fields of that one. The list has
/// room for the next generation of the account `id` only without the time that account was last used.
fn leave_room_for_the_generation_alone(store: &Store<Memory>, mut rows: Vec<Account>, id: &str) {
    let last = rows.len();
    rows.push(Account { id: "other".to_owned(), ..Account::default() });
    let mut list = Accounts { accounts: rows, active: Some("other".to_owned()), ..Accounts::default() };
    let mut json = serde_json::to_value(&list).unwrap();
    for field in ["service", "user", "email", "added", "last_used"] {
        json["accounts"][last].as_object_mut().unwrap().remove(field);
    }
    let room = usize::try_from(accounts::MAX_BYTES).unwrap() - serde_json::to_vec(&json).unwrap().len();
    list.accounts[last].display = "x".repeat(room);
    json["accounts"][last]["display"] = list.accounts[last].display.clone().into();
    let path = store.path().unwrap();
    std::fs::write(&path, serde_json::to_vec(&json).unwrap()).unwrap();
    list.accounts.iter_mut().find(|account| account.id == id).unwrap().generation = 10;
    assert!(accounts::encode_forgotten(&path, &list, id).is_none() && accounts::encode_leaving(&path, &list, id).is_some());
}

#[test]
fn an_account_can_be_forgotten_when_the_list_has_room_for_the_generation_alone() {
    let computer = Computer::new();
    let store = computer.installed();
    let row = plain_row(store.sign_in(&sam(), &secret("a-session"), NOW).unwrap());
    leave_room_for_the_generation_alone(&store, vec![row.clone()], &row.id);

    store.forget(&row.id).unwrap();
    assert_eq!(computer.keychain.count(), 0);
    let left = store.accounts().unwrap();
    assert_eq!(left.accounts[0], Account { generation: 10, added: 0, last_used: 0, ..row });
    assert!(left.tombstones.is_empty());
}

/// Only the time of its last use says that the service uses Sam's account. Another person's session must
/// not be the answer there once Sam's token is cleared.
#[test]
fn a_service_goes_on_using_a_forgotten_account_whose_last_use_has_no_room() {
    let computer = Computer::new();
    let store = computer.installed();
    let [pat, lee] = ["pat", "lee"].map(|user| {
        let person = NewAccount { service: SERVICE.to_owned(), user: user.to_owned(), ..NewAccount::default() };
        plain_row(store.sign_in(&person, &secret("another-session"), NOW).unwrap())
    });
    let sam = plain_row(store.sign_in(&sam(), &secret("a-session"), NOW).unwrap());
    let rows = vec![Account { last_used: NOW - 20, ..pat.clone() }, Account { last_used: NOW - 10, ..lee.clone() }, sam.clone()];
    leave_room_for_the_generation_alone(&store, rows, &sam.id);
    let in_use = |list: &Accounts| list.current_for_service(SERVICE).unwrap().id.clone();
    let before = store.accounts().unwrap();
    assert_eq!(in_use(&before), sam.id);

    store.forget(&sam.id).unwrap();
    let left = store.accounts().unwrap();
    assert_eq!(in_use(&left), sam.id);
    assert!(!matches!(store.shared_for_service(SERVICE).unwrap(), Shared::Session { .. }), "nobody else is signed in instead");
    let order: Vec<(&str, i64)> = left.accounts.iter().take(3).map(|account| (account.id.as_str(), account.last_used)).collect();
    assert_eq!(order, [(sam.id.as_str(), 0), (lee.id.as_str(), 0), (pat.id.as_str(), 0)], "the last one used is the first");

    // The list with the tombstone is what a call that is cut short leaves.
    // An earlier build drops the account in use at each service when it writes the list next.
    let path = store.path().unwrap();
    for recorded in [false, true] {
        let mut leaving = before.clone();
        if recorded {
            leaving.active_by_service.insert(SERVICE.to_owned(), sam.id.clone());
        }
        let too_much = serde_json::to_vec(&leaving).unwrap().len() - usize::try_from(accounts::MAX_BYTES).unwrap();
        let filled = &mut leaving.accounts.last_mut().unwrap().display;
        filled.truncate(filled.len() - too_much);
        leaving.bury(&sam.id, 9).unwrap();
        assert!(accounts::encode_whole(&path, &leaving).is_none(), "recorded: {recorded}");
        let mut left: Accounts = serde_json::from_slice(&accounts::encode_leaving(&path, &leaving, &sam.id).unwrap()).unwrap();
        left.active_by_service.clear();
        assert_eq!(in_use(&left), sam.id, "recorded: {recorded}");
        assert_eq!(left.get(&sam.id).unwrap().last_used, 0, "recorded: {recorded}");
    }
}

/// The service uses Sam's account and used Lee's before it. Lee's row has no time once it is forgotten,
/// and is still the next one when Sam's is gone, not Pat's, whose token is there. Lee's and Pat's last
/// uses can also be the same, and the order of the rows then decides. A list another program wrote can
/// have times before 0.
#[test]
fn a_forgotten_account_whose_last_use_has_no_room_keeps_its_place_behind_the_one_in_use() {
    for (sam_used, lee_used, pat_used) in [(NOW, NOW - 10, NOW - 20), (NOW, NOW - 10, NOW - 10), (-10, -20, -30)] {
        let case = format!("last uses {sam_used}, {lee_used} and {pat_used}");
        let computer = Computer::new();
        let store = computer.installed();
        let [pat, lee] = ["pat", "lee"].map(|user| {
            let person = NewAccount { service: SERVICE.to_owned(), user: user.to_owned(), ..NewAccount::default() };
            plain_row(store.sign_in(&person, &secret("another-session"), NOW).unwrap())
        });
        let sam = plain_row(store.sign_in(&sam(), &secret("a-session"), NOW).unwrap());
        let mut rows = vec![
            Account { last_used: pat_used, ..pat.clone() },
            Account { last_used: lee_used, ..lee.clone() },
            Account { last_used: sam_used, ..sam.clone() },
        ];
        if lee_used == pat_used {
            rows.swap(0, 1);
        }
        leave_room_for_the_generation_alone(&store, rows, &lee.id);

        store.forget(&lee.id).unwrap();
        let mut left = store.accounts().unwrap();
        let times = [&sam, &lee, &pat].map(|account| left.get(&account.id).unwrap().last_used);
        assert_eq!(times, [sam_used.max(0), 0, 0], "{case}");
        assert_eq!(left.current_for_service(SERVICE).unwrap().id, sam.id, "{case}: the account in use");
        left.remove_with_tombstone(&sam.id, 9).unwrap();
        assert_eq!(left.current_for_service(SERVICE).unwrap().id, lee.id, "{case}: the next account");
    }
}

/// Another program wrote the rows without all their fields, so not even the smallest form of the list
/// fits. A refresh could go through once another change makes room.
#[test]
fn forgetting_says_so_when_the_list_has_no_room_for_a_change() {
    let computer = Computer::new();
    let store = computer.installed();
    let id = store.sign_in(&sam(), &secret("a-session"), NOW).unwrap().id;
    let list = |display: &str| {
        format!(r#"{{"format":1,"accounts":[{{"id":"{id}","service":"{SERVICE}","user":"{USER}"}},{{"id":"other","display":"{display}"}}]}}"#)
    };
    let room = usize::try_from(accounts::MAX_BYTES).unwrap() - list("").len();
    let full = list(&"x".repeat(room));
    let path = store.path().unwrap();
    std::fs::write(&path, &full).unwrap();

    let forgotten = store.forget(&id);
    assert!(matches!(forgotten, Err(Error::Io(_))), "{forgotten:?}");
    assert_eq!(computer.keychain.count(), 0, "the entry is cleared all the same");
    assert!(std::fs::read(&path).unwrap() == full.as_bytes(), "the list is as it was");
}

/// A list that only fits once the account is gone is no reason to keep the account. The next
/// generation after 9 takes one more byte.
#[test]
fn an_account_whose_row_is_too_large_to_write_again_can_be_signed_out() {
    for generation in [0, 9] {
        let computer = Computer::new();
        let store = computer.installed();
        let id = store.sign_in(&sam(), &secret("a-session"), NOW).unwrap().id;
        let list = fill_the_list(&store, generation);
        assert_eq!(token(&store), some("a-session"), "generation {generation}");

        let refusing = Store::at(Some(computer.installed_dir()), Refusing { tokens: computer.keychain.clone(), puts: true });
        let refused = refusing.discard(&id);
        assert!(matches!(refused, Err(Error::Keychain(_))), "generation {generation}: {refused:?}");
        assert_eq!(store.accounts().unwrap(), list, "generation {generation}: a refused sign-out leaves the row as it was");

        store.discard(&id).unwrap();
        let after = store.accounts().unwrap();
        assert!(after.accounts.is_empty(), "generation {generation}");
        assert_eq!(after.tombstone_generation(&id), Some(generation + 1));
        assert_eq!(computer.keychain.count(), 0, "generation {generation}");
    }
}

/// Makes the list exactly as large as a list can be, with its first account at `generation`.
/// It is stored without line breaks, which every write adds.
fn fill_the_list(store: &Store<Memory>, generation: u32) -> Accounts {
    let mut list = store.accounts().unwrap();
    list.accounts[0].generation = generation;
    list.accounts[0].display.clear();
    let room = usize::try_from(accounts::MAX_BYTES).unwrap() - serde_json::to_vec(&list).unwrap().len();
    list.accounts[0].display = "x".repeat(room);
    std::fs::write(store.path().unwrap(), serde_json::to_vec(&list).unwrap()).unwrap();
    list
}

/// The earlier entry was already gone when the portable folder first looked.
#[test]
fn a_token_the_installed_applications_store_later_is_not_taken() {
    let computer = Computer::new();
    let account = computer.earlier_build_signs_in(&computer.portable_dir("usb"), "earlier");
    computer.keychain.remove(&account.id).unwrap();
    let portable = computer.portable();
    assert_eq!(token(&portable), None);
    computer.installed().sign_in(&sam(), &secret("installed"), NOW).unwrap();
    assert_eq!(token(&portable), None);
    assert!(!portable.has_token(&account.id).unwrap());
}

/// One application of the folder is updated and another one is not.
#[test]
fn an_earlier_build_in_the_folder_does_not_change_the_token_of_an_updated_one() {
    let computer = Computer::new();
    let portable = computer.portable();
    portable.sign_in(&sam(), &secret("updated"), NOW).unwrap();
    computer.earlier_build_signs_in(&computer.portable_dir("usb"), "earlier");
    assert_eq!(token(&portable), some("updated"));
}

#[test]
fn an_own_entry_that_is_not_a_token_is_damaged_and_not_replaced_by_the_earlier_one() {
    let computer = Computer::new();
    let dir = computer.portable_dir("usb");
    let id = computer.earlier_build_signs_in(&dir, "earlier").id;
    let store = Store::at(Some(dir), NotText::default());
    assert!(matches!(store.shared(), Shared::Unreadable { .. }));
    assert!(!store.has_token(&id).unwrap());
    store.sign_in(&sam(), &secret("new"), NOW).unwrap();
    assert_eq!(token(&store), some("new"));
}

/// A keychain that reads and does not remove, and writes only when `puts` is set.
struct Refusing {
    tokens: Memory,
    puts: bool,
}

impl TokenStore for Refusing {
    fn available(&self) -> Result<(), String> {
        self.tokens.available()
    }
    fn get(&self, handle: &str) -> Result<Option<Secret>, String> {
        self.tokens.get(handle)
    }
    fn put(&self, handle: &str, token: &Secret) -> Result<(), String> {
        if self.puts { self.tokens.put(handle, token) } else { Err("the keychain refuses".to_owned()) }
    }
    fn remove(&self, _: &str) -> Result<(), String> {
        Err("the keychain refuses".to_owned())
    }
}

#[test]
fn a_copy_that_fails_signs_nobody_out_and_is_tried_again() {
    let computer = Computer::new();
    let dir = computer.portable_dir("usb");
    let id = computer.earlier_build_signs_in(&dir, "earlier").id;
    let refusing = Store::at(Some(dir), Refusing { tokens: computer.keychain.clone(), puts: false });
    assert_eq!(token(&refusing), some("earlier"));
    assert_eq!(computer.keychain.count(), 1);

    assert_eq!(token(&computer.portable()), some("earlier"));
    computer.keychain.remove(&id).unwrap();
    assert_eq!(token(&computer.portable()), some("earlier"));
}

/// A keychain that counts the reads of one entry. Something else happens during the first of them.
struct DuringRead<'a> {
    tokens: Memory,
    entry: String,
    reads: Cell<usize>,
    meanwhile: Box<dyn Fn() + 'a>,
}

impl TokenStore for DuringRead<'_> {
    fn available(&self) -> Result<(), String> {
        self.tokens.available()
    }
    fn get(&self, handle: &str) -> Result<Option<Secret>, String> {
        let token = self.tokens.get(handle);
        if handle == self.entry {
            self.reads.set(self.reads.get() + 1);
            if self.reads.get() == 1 {
                (self.meanwhile)();
            }
        }
        token
    }
    fn put(&self, handle: &str, token: &Secret) -> Result<(), String> {
        self.tokens.put(handle, token)
    }
    fn remove(&self, handle: &str) -> Result<(), String> {
        self.tokens.remove(handle)
    }
}

/// What a portable folder's first read answers when something else happens during it, and how often it
/// read the earlier entry.
fn first_read(computer: &Computer, meanwhile: impl Fn(&Account)) -> (Option<String>, usize) {
    let dir = computer.portable_dir("usb");
    let account = computer.earlier_build_signs_in(&dir, "earlier");
    let entry = account.id.clone();
    let tokens = DuringRead { tokens: computer.keychain.clone(), entry, reads: Cell::new(0), meanwhile: Box::new(move || meanwhile(&account)) };
    let store = Store::at(Some(dir), tokens);
    (token(&store), store.tokens.reads.get())
}

/// A keychain can ask the person at each read, and the second read would be with the lock held.
#[test]
fn the_earlier_entry_is_read_once() {
    let computer = Computer::new();
    assert_eq!(first_read(&computer, |_| {}), (some("earlier"), 1));
    assert_eq!(token(&computer.portable()), some("earlier"));
}

#[test]
fn a_change_during_the_copy_wins() {
    let computer = Computer::new();
    let signed_out = first_read(&computer, |account| computer.portable().discard(&account.id).unwrap());
    assert_eq!(signed_out.0, None);
    assert_eq!(computer.keychain.count(), 1, "only the entry of the earlier build is left");

    let computer = Computer::new();
    let refreshed = first_read(&computer, |account| {
        computer.portable().update_token(&account.id, account.generation, &secret("refreshed"), NOW).unwrap();
    });
    assert_eq!(refreshed.0, some("refreshed"));

    let computer = Computer::new();
    let forgotten = first_read(&computer, |account| computer.portable().forget(&account.id).unwrap());
    assert_eq!(forgotten.0, None);

    let computer = Computer::new();
    let earlier_build = first_read(&computer, |_| drop(computer.earlier_build_signs_in(&computer.portable_dir("usb"), "again")));
    assert_eq!(earlier_build.0, some("again"));
    assert_eq!(token(&computer.portable()), some("again"));
}

#[test]
fn a_session_file_moves_to_the_portable_folders_own_entry() {
    let computer = Computer::new();
    let file = session_file(&computer);
    let id = computer.installed().sign_in(&sam(), &secret("installed"), NOW).unwrap().id;
    let portable = computer.portable();
    assert!(!portable.has_token(&id).unwrap(), "the installed applications' token is not this folder's");
    assert!(matches!(crate::migrate::adopt(&portable, &file, NOW), Ok(Adopted::Taken(_))));
    assert!(!file.exists());
    assert_eq!(token(&portable), some("from-file"));
    assert_eq!(token(&computer.installed()), some("installed"));
}

/// A session file of the account, as an application wrote it beside its own settings.
fn session_file(computer: &Computer) -> PathBuf {
    let file = computer.root.path().join("session.json");
    std::fs::write(&file, format!(r#"{{"service":"{SERVICE}","token":"from-file","user":"{USER}"}}"#)).unwrap();
    file
}

/// The installed applications sign out before anything has read the portable folder's sign-in.
#[test]
fn a_session_file_goes_once_the_portable_folder_has_its_own_token() {
    let computer = Computer::new();
    let file = session_file(&computer);
    computer.earlier_build_signs_in(&computer.installed_dir(), "earlier");
    let account = computer.earlier_build_signs_in(&computer.portable_dir("usb"), "earlier");
    let portable = computer.portable();

    assert_eq!(crate::migrate::adopt(&portable, &file, NOW), Ok(Adopted::Taken(account.clone())));
    assert!(!file.exists());
    computer.installed().discard(&account.id).unwrap();
    assert!(!computer.keychain.has(&account.id));
    assert_eq!(token(&portable), some("earlier"));
}

/// The portable folder has a sign-in of its own already, and the file is an old one.
#[test]
fn a_session_file_does_not_replace_the_portable_folders_own_token() {
    let computer = Computer::new();
    let file = session_file(&computer);
    let (installed, portable) = (computer.installed(), computer.portable());
    installed.sign_in(&sam(), &secret("installed"), NOW).unwrap();
    let account = portable.sign_in(&sam(), &secret("portable"), NOW).unwrap();
    assert_eq!(crate::migrate::adopt(&portable, &file, NOW + 1), Ok(Adopted::Taken(account)));
    assert!(!file.exists());
    assert_eq!(token(&portable), some("portable"));
    assert_eq!(token(&installed), some("installed"));
}

/// The installed applications sign in to the account again after the update and before the portable
/// folder first uses it.
#[test]
fn the_copy_is_of_the_token_the_installed_applications_have_now() {
    let computer = Computer::new();
    let id = computer.earlier_build_signs_in(&computer.portable_dir("usb"), "earlier").id;
    let installed = computer.installed();
    installed.sign_in(&sam(), &secret("newer"), NOW).unwrap();
    let portable = computer.portable();
    assert_eq!(token(&portable), some("newer"));
    installed.discard(&id).unwrap();
    assert_eq!(token(&portable), some("newer"));
}

/// The folder's id can't be put on disk. A token under an id that no later start can read would be lost.
#[test]
fn a_session_file_stays_when_the_folders_id_cannot_be_written() {
    let computer = Computer::new();
    let file = session_file(&computer);
    let dir = computer.portable_dir("usb");
    let earlier = computer.earlier_build_signs_in(&dir, "earlier").id;
    let keychain = BlocksIdFile { tokens: computer.keychain.clone(), earlier, copying: Cell::new(false), id_file: dir.join(own_entries::FILE) };
    let store = Store::at(Some(dir), keychain);
    let refused = crate::migrate::adopt(&store, &file, NOW);
    assert!(matches!(refused, Err(Error::Io(_))), "{refused:?}");
    assert!(file.exists());
    assert_eq!(computer.keychain.count(), 1, "only the earlier entry is there");
}

/// A keychain during whose reads a folder takes the place of the file with the suite folder's id. That
/// happens after the earlier entry is read, when the copy looks at the folder's own entry again.
struct BlocksIdFile {
    tokens: Memory,
    earlier: String,
    copying: Cell<bool>,
    id_file: PathBuf,
}

impl TokenStore for BlocksIdFile {
    fn available(&self) -> Result<(), String> {
        self.tokens.available()
    }
    fn get(&self, handle: &str) -> Result<Option<Secret>, String> {
        if handle == self.earlier {
            self.copying.set(true);
        } else if self.copying.get() {
            std::fs::create_dir(&self.id_file).unwrap();
        }
        self.tokens.get(handle)
    }
    fn put(&self, handle: &str, token: &Secret) -> Result<(), String> {
        self.tokens.put(handle, token)
    }
    fn remove(&self, handle: &str) -> Result<(), String> {
        self.tokens.remove(handle)
    }
}

/// The keychain refuses the write, or the lock for the copy can't be taken.
#[test]
fn a_session_file_stays_when_the_portable_folder_gets_no_token_of_its_own() {
    for puts in [false, true] {
        let computer = Computer::new();
        let file = session_file(&computer);
        let dir = computer.portable_dir("usb");
        let account = computer.earlier_build_signs_in(&dir, "earlier");
        let entries = dir.join(own_entries::FILE);
        let lock = dir.join("accounts.json.lock");
        if puts {
            std::fs::create_dir(&lock).unwrap();
        }
        let refusing = Store::at(Some(dir), Refusing { tokens: computer.keychain.clone(), puts });
        let refused = crate::migrate::adopt(&refusing, &file, NOW);
        assert!(matches!((&refused, puts), (Err(Error::Keychain(_)), false) | (Err(Error::Io(_)), true)), "puts: {puts}, got {refused:?}");
        assert!(file.exists(), "puts: {puts}");
        assert_eq!(computer.keychain.count(), 1, "puts: {puts}: only the earlier entry is there");
        assert!(!puts || !entries.exists(), "nothing is written without the lock");

        // The installed applications sign out, and the next start finds the session in the file.
        computer.keychain.remove(&account.id).unwrap();
        if puts {
            std::fs::remove_dir(&lock).unwrap();
        }
        let portable = computer.portable();
        assert!(matches!(crate::migrate::adopt(&portable, &file, NOW), Ok(Adopted::Taken(_))), "puts: {puts}");
        assert!(!file.exists(), "puts: {puts}");
        assert_eq!(token(&portable), some("from-file"), "puts: {puts}");
    }
}

/// Another application signs in while the keychain is read for an account that was not on the list.
#[test]
fn a_session_file_does_not_replace_a_sign_in_that_lands_meanwhile() {
    let computer = Computer::new();
    let file = session_file(&computer);
    let entry = accounts::handle(SERVICE, USER);
    computer.keychain.put(&entry, &secret("no row")).unwrap();
    let meanwhile = || drop(computer.installed().sign_in(&sam(), &secret("newer"), NOW).unwrap());
    let tokens = DuringRead { tokens: computer.keychain.clone(), entry, reads: Cell::new(0), meanwhile: Box::new(meanwhile) };
    let store = Store::at(Some(computer.installed_dir()), tokens);
    assert!(matches!(crate::migrate::adopt(&store, &file, NOW), Ok(Adopted::Taken(_))));
    assert!(!file.exists());
    assert_eq!(token(&computer.installed()), some("newer"));
}

/// Another application of the folder clears its token after the earlier entry was read and before it
/// is copied. The file's token does not take its place in the same call.
#[test]
fn a_session_file_goes_only_for_a_token_that_is_still_there() {
    let computer = Computer::new();
    let file = session_file(&computer);
    let dir = computer.portable_dir("usb");
    let account = computer.earlier_build_signs_in(&dir, "earlier");
    let meanwhile = || computer.portable().forget(&account.id).unwrap();
    let tokens = DuringRead { tokens: computer.keychain.clone(), entry: account.id.clone(), reads: Cell::new(0), meanwhile: Box::new(meanwhile) };
    let store = Store::at(Some(dir), tokens);
    let adopted = crate::migrate::adopt(&store, &file, NOW);
    assert!(matches!(adopted, Err(Error::StaleGeneration { .. })), "{adopted:?}");
    assert_eq!(store.tokens.reads.get(), 1, "a keychain can ask the person at each read");
    assert!(file.exists());
    assert_eq!(token(&computer.portable()), None);

    assert!(matches!(crate::migrate::adopt(&store, &file, NOW), Ok(Adopted::Taken(_))));
    assert_eq!(store.tokens.reads.get(), 1, "the folder's own entry answers");
    assert!(!file.exists());
    assert_eq!(token(&computer.portable()), some("from-file"));
}

/// The bytes of the earlier entry are not a token, or the keychain refuses one read or both.
#[test]
fn a_session_file_replaces_a_damaged_entry_and_waits_for_a_refused_one() {
    let refused = || Err("the keychain is locked".to_owned());
    for (holds, damaged) in [(Ok(false), true), (Ok(true), false), (refused(), false)] {
        let computer = Computer::new();
        let file = session_file(&computer);
        let dir = computer.portable_dir("usb");
        let account = computer.earlier_build_signs_in(&dir, "earlier");
        let shown = format!("{holds:?}");
        let store = Store::at(Some(dir), Unreadable { tokens: computer.keychain.clone(), entry: account.id, holds });
        let adopted = crate::migrate::adopt(&store, &file, NOW);
        if damaged {
            assert!(matches!(adopted, Ok(Adopted::Taken(_))), "{shown}: {adopted:?}");
            assert_eq!(token(&store), some("from-file"), "{shown}");
        } else {
            assert!(matches!(adopted, Err(Error::Keychain(_))), "{shown}: {adopted:?}");
            assert_eq!(computer.keychain.count(), 1, "{shown}: only the earlier entry is there");
        }
        assert_eq!(file.exists(), !damaged, "{shown}");
    }
}

/// A keychain that does not hand out one entry, and answers `holds` when asked whether it is a token.
struct Unreadable {
    tokens: Memory,
    entry: String,
    holds: Result<bool, String>,
}

impl TokenStore for Unreadable {
    fn available(&self) -> Result<(), String> {
        self.tokens.available()
    }
    fn get(&self, handle: &str) -> Result<Option<Secret>, String> {
        if handle == self.entry { Err("the entry can't be read".to_owned()) } else { self.tokens.get(handle) }
    }
    fn holds_token(&self, handle: &str) -> Result<bool, String> {
        if handle == self.entry { self.holds.clone() } else { self.tokens.holds_token(handle) }
    }
    fn put(&self, handle: &str, token: &Secret) -> Result<(), String> {
        self.tokens.put(handle, token)
    }
    fn remove(&self, handle: &str) -> Result<(), String> {
        self.tokens.remove(handle)
    }
}

// ---- the file ----------------------------------------------------------------

#[test]
fn a_file_this_build_cannot_use_refuses_and_changes_nothing() {
    let id = "0123456789abcdef01234567";
    let unusable = [
        "not JSON".to_owned(),
        format!(r#"{{"format":2,"id":"{id}"}}"#),
        format!(r#"{{"id":"{id}"}}"#),
        r#"{"format":1,"id":""}"#.to_owned(),
        r#"{"format":1,"id":"0123456789abcdef0123456/"}"#.to_owned(),
        " ".repeat(2 << 20),
    ];
    for text in unusable {
        let shown = &text[..text.len().min(60)];
        let computer = Computer::new();
        let account = computer.earlier_build_signs_in(&computer.portable_dir("usb"), "earlier");
        let file = computer.portable_dir("usb").join(own_entries::FILE);
        std::fs::write(&file, &text).unwrap();
        let portable = computer.portable();
        assert!(matches!(portable.shared(), Shared::Unreadable { .. }), "{shown}");
        let refused = [
            portable.sign_in(&sam(), &secret("new"), NOW).map(drop),
            portable.update_token(&account.id, account.generation, &secret("new"), NOW).map(drop),
            portable.discard(&account.id),
            portable.forget(&account.id),
            portable.has_token(&account.id).map(drop),
        ];
        assert!(refused.iter().all(|r| matches!(r, Err(Error::Malformed(_)))), "{shown}: {refused:?}");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), text, "{shown}");
        assert_eq!(computer.keychain.get(&account.id).unwrap(), Some(secret("earlier")), "{shown}");
        assert_eq!(computer.keychain.count(), 1, "{shown}");
    }
}

/// The source has more bytes than the file had when its length was looked at.
#[test]
fn a_read_stops_one_byte_past_the_limit() {
    for (length, fits, read) in [(0, true, 0), (100, true, 100), (101, false, 101), (5_000, false, 101)] {
        let mut bytes = Vec::new();
        assert_eq!(accounts::read_up_to(&vec![b' '; length][..], 100, &mut bytes).unwrap(), fits, "{length} bytes");
        assert_eq!(bytes.len(), read, "{length} bytes");
    }
}

#[test]
fn an_entry_is_cleared_when_the_folder_cannot_be_read_or_changed() {
    let computer = Computer::new();
    let portable = computer.portable();
    let id = portable.sign_in(&sam(), &secret("portable"), NOW).unwrap().id;
    std::fs::write(portable.path().unwrap(), b"not JSON").unwrap();
    let lock = computer.portable_dir("usb").join("accounts.json.lock");
    std::fs::remove_file(&lock).unwrap();
    std::fs::create_dir(&lock).unwrap();
    assert!(matches!(portable.discard(&id), Err(Error::Io(_))), "the lock cannot be taken");
    portable.forget(&id).unwrap();
    assert_eq!(computer.keychain.count(), 0);

    let computer = Computer::new();
    let dir = computer.portable_dir("usb");
    let id = computer.earlier_build_signs_in(&dir, "earlier").id;
    let portable = computer.portable();
    assert_eq!(token(&portable), some("earlier"));
    std::fs::remove_file(dir.join("accounts.json.lock")).unwrap();
    std::fs::create_dir(dir.join("accounts.json.lock")).unwrap();
    portable.forget(&id).unwrap();
    assert_eq!(token(&portable), None, "an account from an earlier build");
}

/// The application that holds the lock may be copying the earlier token, and its write would undo the
/// sign-out.
#[test]
fn forgetting_is_refused_while_another_application_keeps_the_lock() {
    let computer = Computer::new();
    let id = computer.earlier_build_signs_in(&computer.portable_dir("usb"), "earlier").id;
    let portable = computer.portable();
    assert_eq!(token(&portable), some("earlier"));
    let forgotten = lock::while_held_elsewhere(&portable.path().unwrap(), || portable.forget(&id));
    assert!(matches!(forgotten, Err(Error::Io(_))), "{forgotten:?}");
    assert_eq!(token(&portable), some("earlier"), "a refused call changes nothing");
    portable.forget(&id).unwrap();
    assert_eq!(token(&portable), None);
}

/// A keychain that refuses the first read of any entry, as one that was just unlocked, and then reads.
struct RefusesOnce {
    tokens: Memory,
    refused: Cell<bool>,
}

impl TokenStore for RefusesOnce {
    fn available(&self) -> Result<(), String> {
        self.tokens.available()
    }
    fn get(&self, handle: &str) -> Result<Option<Secret>, String> {
        if self.refused.replace(true) { self.tokens.get(handle) } else { Err("the keychain is locked".to_owned()) }
    }
    fn put(&self, handle: &str, token: &Secret) -> Result<(), String> {
        self.tokens.put(handle, token)
    }
    fn remove(&self, handle: &str) -> Result<(), String> {
        self.tokens.remove(handle)
    }
}

/// A session file would otherwise be removed as one the keychain already holds.
#[test]
fn the_note_is_no_token_after_a_refused_read_either() {
    let computer = Computer::new();
    let dir = computer.portable_dir("usb");
    let id = computer.earlier_build_signs_in(&dir, "earlier").id;
    let portable = computer.portable();
    let has_token = || Store::at(Some(dir.clone()), RefusesOnce { tokens: computer.keychain.clone(), refused: Cell::new(false) }).has_token(&id);
    assert_eq!(token(&portable), some("earlier"));
    assert_eq!(has_token(), Ok(true));
    portable.forget(&id).unwrap();
    assert_eq!(has_token(), Ok(false));
}

/// A keychain that notes for each write whether the accounts lock of the folder was held.
struct LockSeen {
    tokens: Memory,
    lock: PathBuf,
    held: RefCell<Vec<bool>>,
}

impl TokenStore for LockSeen {
    fn available(&self) -> Result<(), String> {
        self.tokens.available()
    }
    fn get(&self, handle: &str) -> Result<Option<Secret>, String> {
        self.tokens.get(handle)
    }
    fn put(&self, handle: &str, token: &Secret) -> Result<(), String> {
        let lock = std::fs::File::options().read(true).write(true).open(&self.lock).unwrap();
        self.held.borrow_mut().push(matches!(lock.try_lock(), Err(std::fs::TryLockError::WouldBlock)));
        self.tokens.put(handle, token)
    }
    fn remove(&self, handle: &str) -> Result<(), String> {
        self.tokens.remove(handle)
    }
}

/// A copy looks at the folder's own entry and then writes it. A note written in between would be lost.
#[test]
fn a_copy_and_the_note_that_there_is_no_token_take_the_lock() {
    let computer = Computer::new();
    let dir = computer.portable_dir("usb");
    let id = computer.earlier_build_signs_in(&dir, "earlier").id;
    let lock = dir.join("accounts.json.lock");
    let store = Store::at(Some(dir), LockSeen { tokens: computer.keychain.clone(), lock, held: RefCell::default() });
    assert_eq!(token(&store), some("earlier"));
    store.forget(&id).unwrap();
    assert_eq!(*store.tokens.held.borrow(), [true, true]);
}

#[test]
fn the_file_holds_no_token_and_a_look_at_an_empty_folder_makes_none() {
    let computer = Computer::new();
    let portable = computer.portable();
    let file = computer.portable_dir("usb").join(own_entries::FILE);
    assert_eq!(token(&portable), None);
    assert!(!portable.has_token("nobody").unwrap());
    portable.discard("nobody").unwrap();
    portable.forget("nobody").unwrap();
    assert!(!file.exists());

    portable.sign_in(&sam(), &secret("a-session"), NOW).unwrap();
    assert!(!std::fs::read_to_string(&file).unwrap().contains("a-session"));
    computer.installed().sign_in(&sam(), &secret("installed"), NOW).unwrap();
    assert!(!computer.installed_dir().join(own_entries::FILE).exists());
}

#[test]
fn two_folders_get_different_ids() {
    let new = || OwnEntries::new(&Accounts::default()).unwrap();
    assert_ne!(new().user("handle"), new().user("handle"));
}

#[test]
fn a_folder_id_without_random_bytes_returns_an_io_error() {
    let result = OwnEntries::new_with(&Accounts::default(), |_| Err(getrandom::Error::UNSUPPORTED));
    assert!(matches!(result, Err(Error::Io(_))));
}
