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
