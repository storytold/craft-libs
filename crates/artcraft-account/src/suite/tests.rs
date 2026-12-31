use super::*;
use craft_suite_account::{Memory, Secret};
use std::path::Path;

const CLOUD: &str = "https://cloud.example";

fn store(dir: &Path, tokens: &Memory) -> SuiteStore<Memory> {
    SuiteStore::new(Store::at(Some(dir.to_owned()), tokens.clone()))
}

fn saved(user: &str, session: &str) -> SavedSignIn {
    SavedSignIn::new(Account::new(user, format!("name-{user}")), Secret::new(session))
}

fn cloud_account() -> NewAccount {
    NewAccount { service: CLOUD.to_owned(), user: "cloud-user".to_owned(), ..NewAccount::default() }
}

/// The session a service would be handed.
fn session_at(suite: &Store<Memory>, service: &str) -> Option<String> {
    match suite.shared_for_service(service).unwrap() {
        Shared::Session { token, .. } => Some(token.expose().to_owned()),
        _ => None,
    }
}

#[test]
fn one_sign_in_serves_every_app() {
    let (dir, tokens) = (tempfile::tempdir().unwrap(), Memory::new());
    let (one, other) = (store(dir.path(), &tokens), store(dir.path(), &tokens));
    assert_eq!(one.get().unwrap(), None);
    one.set(&saved("a", "first")).unwrap();
    assert_eq!(other.get().unwrap(), Some(saved("a", "first")));
    // A new session of the same person replaces the old one.
    other.set(&saved("a", "second")).unwrap();
    assert_eq!(one.get().unwrap(), Some(saved("a", "second")));
    one.delete().unwrap();
    one.delete().unwrap();
    assert_eq!(other.get().unwrap(), None);
    assert_eq!(tokens.count(), 0);
}

#[test]
fn a_portable_folder_and_the_installed_apps_sign_in_and_out_apart() {
    let (dir, tokens) = (tempfile::tempdir().unwrap(), Memory::new());
    let installed = store(&dir.path().join("installed"), &tokens);
    let portable = store(&dir.path().join(craft_suite_account::paths::PORTABLE_DIR), &tokens);
    installed.set(&saved("a", "first")).unwrap();
    assert_eq!(portable.get().unwrap(), None);
    portable.set(&saved("a", "second")).unwrap();
    assert_eq!(installed.get().unwrap(), Some(saved("a", "first")));
    portable.delete().unwrap();
    assert_eq!(portable.get().unwrap(), None);
    assert_eq!(installed.get().unwrap(), Some(saved("a", "first")));
}

#[test]
fn another_person_replaces_the_one_before() {
    let (dir, tokens) = (tempfile::tempdir().unwrap(), Memory::new());
    let store = store(dir.path(), &tokens);
    store.set(&saved("a", "first")).unwrap();
    store.set(&saved("b", "second")).unwrap();
    assert_eq!(store.get().unwrap(), Some(saved("b", "second")));
    assert_eq!(tokens.count(), 1);
    store.delete().unwrap();
    assert_eq!(store.get().unwrap(), None);
}

/// A build from before Craft ID keeps to the website's entry, and gets no tokens from this one.
#[test]
fn one_of_the_two_ways_to_sign_in_is_kept() {
    // The clock can go on or be set back between the two sign-ins.
    for later in [60, -60] {
        let (dir, tokens) = (tempfile::tempdir().unwrap(), Memory::new());
        let store = store(dir.path(), &tokens);
        store.set(&saved("a", "first")).unwrap();
        store.set(&saved("a", "craft-id:second")).unwrap();
        assert_eq!(store.get().unwrap(), Some(saved("a", "craft-id:second")));
        assert_eq!((tokens.count(), session_at(&store.accounts, SERVICE)), (1, None));

        // The earlier build signs in, and leaves the entry it does not know.
        let new = NewAccount { service: SERVICE.to_owned(), user: "b".to_owned(), display: "name-b".to_owned(), ..NewAccount::default() };
        store.accounts.sign_in_for_service(&new, &Secret::new("third"), now() + later).unwrap();
        assert_eq!(store.get().unwrap(), Some(saved("b", "third")), "{later}");
        store.delete().unwrap();
        assert_eq!((store.get().unwrap(), tokens.count()), (None, 0));
    }
}

/// Removing the website's account can stop between its session and its entry on the list.
#[test]
fn an_entry_of_the_website_without_a_session_does_not_hide_a_craft_id_sign_in() {
    let (dir, tokens) = (tempfile::tempdir().unwrap(), Memory::new());
    let store = store(dir.path(), &tokens);
    store.set(&saved("a", "craft-id:first")).unwrap();
    let old = NewAccount { service: SERVICE.to_owned(), user: "b".to_owned(), ..NewAccount::default() };
    store.accounts.sign_in_for_service(&old, &Secret::new("second"), now()).unwrap();
    let handle = accounts::handle(SERVICE, "b");
    tokens.remove(&handle).unwrap();
    assert_eq!(store.get().unwrap(), Some(saved("a", "craft-id:first")));
    // Nor does one whose session cannot go into a request.
    tokens.put(&handle, &Secret::new("not a session")).unwrap();
    assert_eq!(store.get().unwrap(), Some(saved("a", "craft-id:first")));
    // Nor does one whose handle is not that of its account.
    let list = dir.path().join("accounts.json");
    let text = std::fs::read_to_string(&list).unwrap();
    assert!(text.contains(&handle));
    std::fs::write(&list, text.replace(&handle, "damaged")).unwrap();
    assert_eq!(store.get().unwrap(), Some(saved("a", "craft-id:first")));
}

#[test]
fn a_website_entry_that_holds_no_session_can_be_replaced() {
    let (dir, tokens) = (tempfile::tempdir().unwrap(), Memory::new());
    let store = store(dir.path(), &tokens);
    store.set(&saved("a", "first")).unwrap();
    tokens.put(&accounts::handle(SERVICE, "a"), &Secret::new("not a session")).unwrap();
    assert_eq!(Session::load(&store).unwrap_err().kind, ErrorKind::Damaged);
    let new = Session::website("second").unwrap();
    assert!(crate::save::save(&new, &Account::new("b", "b"), &store).is_ok());
    assert_eq!(store.get().unwrap().unwrap().session.expose(), "second");
}

#[test]
fn cloud_storage_and_artcraft_keep_their_own_accounts() {
    let (dir, tokens) = (tempfile::tempdir().unwrap(), Memory::new());
    let suite = Store::at(Some(dir.path().to_owned()), tokens.clone());
    let store = store(dir.path(), &tokens);

    // ArtCraft alone is not offered to an app that asks for no service, nor to cloud storage.
    store.set(&saved("a", "artcraft")).unwrap();
    assert!(matches!(suite.shared(), Shared::None));
    assert_eq!(session_at(&suite, CLOUD), None);

    suite.sign_in(&cloud_account(), &Secret::new("cloud"), 1).unwrap();
    assert_eq!(store.get().unwrap(), Some(saved("a", "artcraft")));

    store.set(&saved("b", "artcraft-2")).unwrap();
    store.delete().unwrap();
    assert_eq!(session_at(&suite, CLOUD).as_deref(), Some("cloud"));
    assert!(matches!(suite.shared(), Shared::Session { token, .. } if token.expose() == "cloud"));

    store.set(&saved("a", "artcraft-3")).unwrap();
    suite.discard(&accounts::handle(CLOUD, "cloud-user")).unwrap();
    assert_eq!(store.get().unwrap(), Some(saved("a", "artcraft-3")));
    assert!(matches!(suite.shared(), Shared::None));
}

#[test]
fn a_computer_that_cannot_keep_a_sign_in_says_so_before_one_starts() {
    let dir = tempfile::tempdir().unwrap();
    let no_folder = SuiteStore::new(Store::at(None, Memory::new()));
    let no_keychain = store(dir.path(), &Memory::missing("no keychain here"));
    for store in [&no_folder, &no_keychain] {
        assert_eq!(store.usable().unwrap_err().kind, ErrorKind::Storage);
        assert_eq!(store.get().unwrap_err().kind, ErrorKind::Storage);
        assert_eq!(store.set(&saved("a", "needle")).unwrap_err().kind, ErrorKind::Storage);
    }
    let mut ran = false;
    assert!(no_folder.exclusive(&mut || ran = true).is_err());
    assert!(!ran);
    assert!(store(dir.path(), &Memory::new()).usable().is_ok());
}

#[test]
fn a_locked_keychain_is_not_signed_out() {
    let (dir, tokens) = (tempfile::tempdir().unwrap(), Memory::new());
    store(dir.path(), &tokens).set(&saved("a", "needle")).unwrap();
    let locked = store(dir.path(), &Memory::refusing("the keychain is locked"));
    for error in [locked.get().unwrap_err(), locked.set(&saved("a", "needle-2")).unwrap_err(), locked.delete().unwrap_err()] {
        assert_eq!(error.kind, ErrorKind::Storage);
        assert!(error.message.contains("the keychain is locked"));
        assert!(!error.message.contains("needle"));
    }
    assert_eq!(store(dir.path(), &tokens).get().unwrap(), Some(saved("a", "needle")));
}

#[test]
fn an_account_list_that_cannot_be_read_is_left_alone() {
    let (dir, tokens) = (tempfile::tempdir().unwrap(), Memory::new());
    let store = store(dir.path(), &tokens);
    store.set(&saved("a", "first")).unwrap();
    let list = store.accounts.path().unwrap();
    std::fs::write(&list, "not a list").unwrap();
    assert!(store.get().is_err() && store.set(&saved("a", "second")).is_err() && store.delete().is_err());
    assert_eq!(std::fs::read_to_string(&list).unwrap(), "not a list");
    assert!(tokens.has(&accounts::handle(SERVICE, "a")));
}

#[test]
fn an_entry_that_does_not_match_its_account_is_damaged_and_can_be_removed() {
    let (dir, tokens) = (tempfile::tempdir().unwrap(), Memory::new());
    let store = store(dir.path(), &tokens);
    store.set(&saved("user-a", "needle")).unwrap();
    let list = store.accounts.path().unwrap();
    let edited = std::fs::read_to_string(&list).unwrap().replace("\"user-a\"", "\"user-b\"");
    std::fs::write(&list, edited).unwrap();
    let why = store.get().unwrap_err();
    assert_eq!(why.kind, ErrorKind::Damaged);
    crate::ArtCraftAccount::forget_unreadable(&why, &store).unwrap();
    assert_eq!(store.get().unwrap(), None);
    assert_eq!(tokens.count(), 0);
}

/// A keychain whose entries hold bytes that are not text, until a sign-in writes one.
struct NotText(Memory);

impl TokenStore for NotText {
    fn available(&self) -> Result<(), String> {
        self.0.available()
    }
    fn get(&self, handle: &str) -> Result<Option<Secret>, String> {
        self.0.get(handle)?.map(Some).ok_or_else(|| "the entry is not text".to_owned())
    }
    fn holds_token(&self, handle: &str) -> Result<bool, String> {
        Ok(self.0.get(handle)?.is_some())
    }
    fn put(&self, handle: &str, token: &Secret) -> Result<(), String> {
        self.0.put(handle, token)
    }
    fn remove(&self, handle: &str) -> Result<(), String> {
        self.0.remove(handle)
    }
}

#[test]
fn a_keychain_entry_that_is_not_a_session_is_damaged_and_can_be_removed() {
    let dir = tempfile::tempdir().unwrap();
    store(dir.path(), &Memory::new()).set(&saved("a", "first")).unwrap();
    let store = SuiteStore::new(Store::at(Some(dir.path().to_owned()), NotText(Memory::new())));
    let why = store.get().unwrap_err();
    assert_eq!(why.kind, ErrorKind::Damaged);
    crate::ArtCraftAccount::forget_unreadable(&why, &store).unwrap();
    assert_eq!(store.get().unwrap(), None);
    store.set(&saved("a", "second")).unwrap();
    assert_eq!(store.get().unwrap(), Some(saved("a", "second")));
}

/// A keychain that is asked for an entry: `true` refuses, `false` holds none. Without answers left
/// it refuses.
struct Answers {
    tokens: Memory,
    refuses: std::sync::Mutex<Vec<bool>>,
}

impl TokenStore for Answers {
    fn available(&self) -> Result<(), String> {
        self.tokens.available()
    }
    fn get(&self, _: &str) -> Result<Option<Secret>, String> {
        let refuses = self.refuses.lock().unwrap().pop().unwrap_or(true);
        if refuses { Err("the keychain is locked".to_owned()) } else { Ok(None) }
    }
    fn put(&self, handle: &str, token: &Secret) -> Result<(), String> {
        self.tokens.put(handle, token)
    }
    fn remove(&self, handle: &str) -> Result<(), String> {
        self.tokens.remove(handle)
    }
}

#[test]
fn a_sign_in_another_app_changes_after_a_refused_read_is_not_damaged() {
    let (dir, tokens) = (tempfile::tempdir().unwrap(), Memory::new());
    store(dir.path(), &tokens).set(&saved("a", "first")).unwrap();
    let locked = |mut refuses: Vec<bool>| {
        refuses.reverse();
        let keychain = Answers { tokens: tokens.clone(), refuses: std::sync::Mutex::new(refuses) };
        SuiteStore::new(Store::at(Some(dir.path().to_owned()), keychain)).get()
    };
    // Removed.
    assert_eq!(locked(vec![true, false, false]).unwrap(), None);
    // Removed and saved again, in a keychain that is still locked.
    assert_eq!(locked(vec![true, false, true, true]).unwrap_err().kind, ErrorKind::Storage);
}

/// A keychain that stores a session and says that it did not.
struct StoresAndFails(Memory);

impl TokenStore for StoresAndFails {
    fn available(&self) -> Result<(), String> {
        self.0.available()
    }
    fn get(&self, handle: &str) -> Result<Option<Secret>, String> {
        self.0.get(handle)
    }
    fn put(&self, handle: &str, token: &Secret) -> Result<(), String> {
        self.0.put(handle, token)?;
        Err("the answer was lost".to_owned())
    }
    fn remove(&self, handle: &str) -> Result<(), String> {
        self.0.remove(handle)
    }
}

#[test]
fn a_session_the_keychain_took_and_reported_as_failed_does_not_stay() {
    let (dir, tokens) = (tempfile::tempdir().unwrap(), Memory::new());
    let failing = SuiteStore::new(Store::at(Some(dir.path().to_owned()), StoresAndFails(tokens.clone())));
    assert_eq!(failing.set(&saved("a", "first")).unwrap_err().kind, ErrorKind::Storage);
    assert!(!tokens.has(&accounts::handle(SERVICE, "a")));
}

/// A keychain another app changes on the first read.
struct SignedInMeanwhile {
    tokens: Memory,
    dir: std::path::PathBuf,
    next: std::sync::Mutex<Option<SavedSignIn>>,
    refuses: bool,
}

impl TokenStore for SignedInMeanwhile {
    fn available(&self) -> Result<(), String> {
        self.tokens.available()
    }
    fn get(&self, handle: &str) -> Result<Option<Secret>, String> {
        if let Some(next) = self.next.lock().unwrap().take() {
            store(&self.dir, &self.tokens).set(&next).unwrap();
        }
        if self.refuses { Err("the keychain is locked".to_owned()) } else { self.tokens.get(handle) }
    }
    fn put(&self, handle: &str, token: &Secret) -> Result<(), String> {
        self.tokens.put(handle, token)
    }
    fn remove(&self, handle: &str) -> Result<(), String> {
        self.tokens.remove(handle)
    }
}

#[test]
fn a_save_the_keychain_refuses_keeps_the_session_another_program_saved_meanwhile() {
    let (dir, tokens) = (tempfile::tempdir().unwrap(), Memory::new());
    let keychain = SignedInMeanwhile { tokens: tokens.clone(), dir: dir.path().to_owned(), next: Some(saved("a", "other")).into(), refuses: true };
    let failing = SuiteStore::new(Store::at(Some(dir.path().to_owned()), keychain));
    assert_eq!(failing.set(&saved("a", "second")).unwrap_err().kind, ErrorKind::Storage);
    assert_eq!(store(dir.path(), &tokens).get().unwrap(), Some(saved("a", "other")));
}

#[test]
fn a_read_finds_a_sign_in_that_switches_ways_while_reading_the_keychain() {
    let (dir, tokens) = (tempfile::tempdir().unwrap(), Memory::new());
    store(dir.path(), &tokens).set(&saved("a", "first")).unwrap();
    let next = saved("a", "craft-id:second");
    let keychain = SignedInMeanwhile { tokens, dir: dir.path().to_owned(), next: Some(next.clone()).into(), refuses: false };
    let reading = SuiteStore::new(Store::at(Some(dir.path().to_owned()), keychain));
    assert_eq!(reading.get().unwrap(), Some(next));
}

/// A keychain in which a build from before Craft ID replaces the website's account on the first read.
struct ReplacedMeanwhile {
    tokens: Memory,
    dir: std::path::PathBuf,
    done: std::cell::Cell<bool>,
}

impl TokenStore for ReplacedMeanwhile {
    fn available(&self) -> Result<(), String> {
        self.tokens.available()
    }
    fn get(&self, handle: &str) -> Result<Option<Secret>, String> {
        if !self.done.replace(true) {
            let store = store(&self.dir, &self.tokens);
            let new = NewAccount { service: SERVICE.to_owned(), user: "b".to_owned(), display: "name-b".to_owned(), ..NewAccount::default() };
            store.accounts.sign_in_for_service(&new, &Secret::new("third"), now()).unwrap();
            store.accounts.discard(&accounts::handle(SERVICE, "a")).unwrap();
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

#[test]
fn a_website_account_that_is_replaced_while_it_is_read_counts_before_craft_id() {
    let (dir, tokens) = (tempfile::tempdir().unwrap(), Memory::new());
    let store = store(dir.path(), &tokens);
    store.set(&saved("a", "craft-id:first")).unwrap();
    let old = NewAccount { service: SERVICE.to_owned(), user: "a".to_owned(), ..NewAccount::default() };
    store.accounts.sign_in_for_service(&old, &Secret::new("second"), now()).unwrap();
    let keychain = ReplacedMeanwhile { tokens, dir: dir.path().to_owned(), done: false.into() };
    let reading = SuiteStore::new(Store::at(Some(dir.path().to_owned()), keychain));
    assert_eq!(reading.get().unwrap(), Some(saved("b", "third")));
}

/// A keychain that stores a session and then puts a folder where the account list was, so the list
/// cannot be written.
struct ThenNoList {
    tokens: Memory,
    list: std::path::PathBuf,
    /// Refuses to remove an entry.
    keeps: bool,
}

impl TokenStore for ThenNoList {
    fn available(&self) -> Result<(), String> {
        self.tokens.available()
    }
    fn get(&self, handle: &str) -> Result<Option<Secret>, String> {
        self.tokens.get(handle)
    }
    fn put(&self, handle: &str, token: &Secret) -> Result<(), String> {
        self.tokens.put(handle, token)?;
        std::fs::remove_file(&self.list).and_then(|()| std::fs::create_dir(&self.list)).map_err(|error| error.to_string())
    }
    fn remove(&self, handle: &str) -> Result<(), String> {
        if self.keeps { Err("the keychain is locked".to_owned()) } else { self.tokens.remove(handle) }
    }
}

#[test]
fn a_session_whose_account_cannot_be_listed_does_not_stay_in_the_keychain() {
    for (user, left) in [("b", None), ("a", Some("second"))] {
        let (dir, tokens) = (tempfile::tempdir().unwrap(), Memory::new());
        let earlier = store(dir.path(), &tokens);
        earlier.set(&saved("a", "first")).unwrap();
        let keychain = ThenNoList { tokens: tokens.clone(), list: earlier.accounts.path().unwrap(), keeps: false };
        let failing = SuiteStore::new(Store::at(Some(dir.path().to_owned()), keychain));
        assert_eq!(failing.set(&saved(user, "second")).unwrap_err().kind, ErrorKind::Storage);
        // An account that is on the list keeps its entry, which `delete` can find.
        let held = tokens.get(&accounts::handle(SERVICE, user)).unwrap();
        assert_eq!(held.as_ref().map(Secret::expose), left, "{user}");
        assert!(tokens.has(&accounts::handle(SERVICE, "a")));
    }
}

#[test]
fn a_session_that_stays_in_the_keychain_after_a_failed_save_is_reported() {
    let (dir, tokens) = (tempfile::tempdir().unwrap(), Memory::new());
    let earlier = store(dir.path(), &tokens);
    earlier.set(&saved("a", "first")).unwrap();
    let keychain = ThenNoList { tokens: tokens.clone(), list: earlier.accounts.path().unwrap(), keeps: true };
    let failing = SuiteStore::new(Store::at(Some(dir.path().to_owned()), keychain));
    let error = failing.set(&saved("b", "needle")).unwrap_err();
    assert_eq!(error.kind, ErrorKind::Storage);
    assert!(error.message.contains("may still be in the keychain (the keychain refused: the keychain is locked)"), "{error:?}");
    assert!(!error.message.contains("needle"));
    assert!(tokens.has(&accounts::handle(SERVICE, "b")));

    // A keychain that never took the session has nothing left in it.
    let empty = tempfile::tempdir().unwrap();
    let error = store(empty.path(), &Memory::refusing("the keychain is locked")).set(&saved("b", "needle")).unwrap_err();
    assert_eq!(error.message, "the keychain refused: the keychain is locked");
}

#[test]
fn only_one_app_changes_the_sign_in_at_a_time() {
    let (dir, tokens) = (tempfile::tempdir().unwrap(), Memory::new());
    let (one, mut other) = (store(dir.path(), &tokens), store(dir.path(), &tokens));
    other.lock_wait = Duration::ZERO;
    let mut refused = None;
    let mut ran = 0;
    one.exclusive(&mut || refused = Some(other.exclusive(&mut || ran += 1))).unwrap();
    let error = refused.unwrap().unwrap_err();
    assert_eq!((error.kind, ran), (ErrorKind::Storage, 0));
    other.exclusive(&mut || ran += 1).unwrap();
    assert_eq!(ran, 1);
}

#[test]
fn a_change_waits_for_the_one_before_it() {
    let (dir, tokens) = (tempfile::tempdir().unwrap(), Memory::new());
    let (one, other) = (store(dir.path(), &tokens), store(dir.path(), &tokens));
    let (started, held) = std::sync::mpsc::channel();
    std::thread::scope(|threads| {
        one.exclusive(&mut || {
            let (other, started) = (&other, started.clone());
            threads.spawn(move || {
                started.send(()).unwrap();
                let mut seen = None;
                other.exclusive(&mut || seen = Some(other.get().unwrap())).unwrap();
                assert_eq!(seen.unwrap(), Some(saved("a", "first")));
            });
            held.recv().unwrap();
            one.set(&saved("a", "first")).unwrap();
        })
        .unwrap();
    });
}

#[test]
fn a_change_that_panics_lets_the_next_one_in() {
    let (dir, tokens) = (tempfile::tempdir().unwrap(), Memory::new());
    let mut store = store(dir.path(), &tokens);
    store.lock_wait = Duration::ZERO;
    let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| store.exclusive(&mut || panic!("in a change"))));
    assert!(panicked.is_err());
    let mut ran = false;
    store.exclusive(&mut || ran = true).unwrap();
    assert!(ran);
}
