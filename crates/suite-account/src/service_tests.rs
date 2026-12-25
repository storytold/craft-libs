//! Tests for one account in use per service: two services never change each other's account,
//! whichever build wrote the file last.

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::accounts::{self, Account, Accounts, Tombstone};
use crate::store::{Memory, TokenStore, reads_as_token};
use crate::{Error, NewAccount, Secret, Shared, Store, paths};

const STORAGE: &str = "https://storage.example.com";
const PICTURES: &str = "https://pictures.example.com";
const NOW: i64 = 1_760_000_000;

fn person(service: &str, user: &str) -> NewAccount {
    NewAccount { service: service.to_owned(), user: user.to_owned(), display: user.to_owned(), email: None, linked: false }
}

fn token(text: &str) -> Secret {
    Secret::new(text)
}

/// The user and the token a service answers with, or `None` when nobody is signed in there.
fn in_use(shared: Shared) -> Option<(String, String)> {
    match shared {
        Shared::Session { account, token } => Some((account.user, token.expose().to_owned())),
        Shared::None => None,
        Shared::Unreadable { why, .. } => panic!("expected a session or nobody, got: {why}"),
    }
}

fn at_service<S: TokenStore>(store: &Store<S>, service: &str) -> Option<(String, String)> {
    in_use(store.shared_for_service(service).unwrap())
}

fn session(user: &str, token: &str) -> Option<(String, String)> {
    Some((user.to_owned(), token.to_owned()))
}

struct Suite {
    dir: tempfile::TempDir,
    keychain: Memory,
    store: Store<Memory>,
}

/// A suite where the storage account came from a sign-in that names no service, as an application
/// that calls [`Store::shared`] makes it.
fn suite_with_storage() -> (Suite, Account) {
    let dir = tempfile::tempdir().unwrap();
    let keychain = Memory::new();
    let store = Store::at(Some(dir.path().to_path_buf()), keychain.clone());
    let storage = store.sign_in(&person(STORAGE, "sam"), &token("storage-sam"), NOW).unwrap();
    (Suite { dir, keychain, store }, storage)
}

/// The file as a build from before `active_by_service` reads and writes it.
#[derive(Serialize, Deserialize)]
struct EarlierFile {
    format: u32,
    #[serde(default)]
    accounts: Vec<Account>,
    #[serde(default)]
    active: Option<String>,
    #[serde(default)]
    tombstones: Vec<Tombstone>,
}

/// One change to the file made by a build from before `active_by_service`.
fn earlier_build(dir: &Path, change: impl FnOnce(&mut EarlierFile)) {
    let path = dir.join(paths::FILE);
    let mut file: EarlierFile = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    change(&mut file);
    std::fs::write(&path, serde_json::to_vec_pretty(&file).unwrap()).unwrap();
}

// ---- one service's changes leave the other alone ----------------------------

#[test]
fn a_sign_in_for_one_service_leaves_the_other_service_on_its_account() {
    let (suite, storage) = suite_with_storage();
    suite.store.sign_in_for_service(&person(PICTURES, "pat"), &token("pictures-pat"), NOW + 10).unwrap();

    assert_eq!(at_service(&suite.store, STORAGE), session("sam", "storage-sam"));
    assert_eq!(at_service(&suite.store, PICTURES), session("pat", "pictures-pat"));
    assert_eq!(in_use(suite.store.shared()), session("sam", "storage-sam"), "an application that names no service stays at storage");

    // The reverse: another storage sign-in, by an application that names no service.
    let other = suite.store.sign_in(&person(STORAGE, "alex"), &token("storage-alex"), NOW + 20).unwrap();
    assert_ne!(other.id, storage.id);
    assert_eq!(at_service(&suite.store, STORAGE), session("alex", "storage-alex"));
    assert_eq!(in_use(suite.store.shared()), session("alex", "storage-alex"));
    assert_eq!(at_service(&suite.store, PICTURES), session("pat", "pictures-pat"));
}

#[test]
fn switching_accounts_at_one_service_leaves_the_other_service_on_its_account() {
    let (suite, _) = suite_with_storage();
    let pat = suite.store.sign_in_for_service(&person(PICTURES, "pat"), &token("pictures-pat"), NOW + 10).unwrap();
    suite.store.sign_in_for_service(&person(PICTURES, "kim"), &token("pictures-kim"), NOW + 20).unwrap();
    let alex = suite.store.sign_in_for_service(&person(STORAGE, "alex"), &token("storage-alex"), NOW + 30).unwrap();
    assert_eq!(in_use(suite.store.shared()), session("alex", "storage-alex"), "the shared answer follows a change at its own service");

    suite.store.set_active_for_service(&pat.id).unwrap();
    assert_eq!(at_service(&suite.store, PICTURES), session("pat", "pictures-pat"));
    assert_eq!(at_service(&suite.store, STORAGE), session("alex", "storage-alex"));
    assert_eq!(in_use(suite.store.shared()), session("alex", "storage-alex"));

    let sam = accounts::handle(STORAGE, "sam");
    suite.store.set_active(&sam).unwrap();
    assert_eq!(at_service(&suite.store, STORAGE), session("sam", "storage-sam"));
    assert_eq!(at_service(&suite.store, PICTURES), session("pat", "pictures-pat"));

    suite.store.set_active_for_service(&alex.id).unwrap();
    assert_eq!(in_use(suite.store.shared()), session("alex", "storage-alex"), "a switch at the shared answer's own service moves it too");
}

#[test]
fn signing_out_of_one_service_leaves_the_other_service_on_its_account() {
    let (suite, storage) = suite_with_storage();
    let pat = suite.store.sign_in_for_service(&person(PICTURES, "pat"), &token("pictures-pat"), NOW + 10).unwrap();

    suite.store.discard(&pat.id).unwrap();
    assert_eq!(at_service(&suite.store, PICTURES), None);
    assert_eq!(at_service(&suite.store, STORAGE), session("sam", "storage-sam"));
    assert_eq!(in_use(suite.store.shared()), session("sam", "storage-sam"));

    suite.store.sign_in_for_service(&person(PICTURES, "pat"), &token("pictures-pat-2"), NOW + 20).unwrap();
    suite.store.discard(&storage.id).unwrap();
    assert_eq!(at_service(&suite.store, STORAGE), None);
    assert_eq!(at_service(&suite.store, PICTURES), session("pat", "pictures-pat-2"));
    assert_eq!(in_use(suite.store.shared()), None, "a storage application is never handed the other service's session");

    suite.store.sign_in_for_service(&person(STORAGE, "sam"), &token("storage-sam-2"), NOW + 30).unwrap();
    assert_eq!(in_use(suite.store.shared()), session("sam", "storage-sam-2"), "the same account signed in again is current again");
}

/// The shared answer never moves to a person nobody chose for it.
#[test]
fn somebody_else_signing_in_after_the_last_sign_out_is_not_the_shared_answer() {
    let (suite, storage) = suite_with_storage();
    suite.store.discard(&storage.id).unwrap();
    let alex = suite.store.sign_in_for_service(&person(STORAGE, "alex"), &token("storage-alex"), NOW + 10).unwrap();
    assert_eq!(at_service(&suite.store, STORAGE), session("alex", "storage-alex"));
    assert_eq!(in_use(suite.store.shared()), None);
    suite.store.set_active(&alex.id).unwrap();
    assert_eq!(in_use(suite.store.shared()), session("alex", "storage-alex"));
}

#[test]
fn a_sign_in_keeps_the_last_use_of_the_account_it_replaces() {
    let (suite, storage) = suite_with_storage();
    let alex = suite.store.sign_in_for_service(&person(STORAGE, "alex"), &token("storage-alex"), NOW + 100).unwrap();
    assert_eq!(alex.last_used, NOW + 100);
    assert_eq!(suite.store.accounts().unwrap().get(&storage.id).unwrap().last_used, NOW);
}

#[test]
fn signing_out_picks_the_most_recently_used_account_at_the_same_service() {
    let (suite, _) = suite_with_storage();
    let pat = suite.store.sign_in_for_service(&person(PICTURES, "pat"), &token("pictures-pat"), NOW + 10).unwrap();
    suite.store.sign_in_for_service(&person(PICTURES, "kim"), &token("pictures-kim"), NOW + 20).unwrap();
    let ann = suite.store.sign_in_for_service(&person(PICTURES, "ann"), &token("pictures-ann"), NOW + 30).unwrap();
    let lee = suite.store.sign_in_for_service(&person(PICTURES, "lee"), &token("pictures-lee"), NOW + 40).unwrap();
    suite.store.touch(&pat.id, NOW + 35).unwrap();

    // Signing out of an account that is not in use changes nothing about which one is.
    suite.store.discard(&ann.id).unwrap();
    assert_eq!(at_service(&suite.store, PICTURES), session("lee", "pictures-lee"));

    // Kim signed in after pat, and pat was used after that.
    suite.store.discard(&lee.id).unwrap();
    assert_eq!(at_service(&suite.store, PICTURES), session("pat", "pictures-pat"));
}

#[test]
fn a_first_sign_in_for_one_service_is_not_offered_to_an_application_that_names_none() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::at(Some(dir.path().to_path_buf()), Memory::new());
    store.sign_in_for_service(&person(PICTURES, "pat"), &token("pictures-pat"), NOW).unwrap();
    assert_eq!(in_use(store.shared()), None);
    assert_eq!(at_service(&store, STORAGE), None);
    assert_eq!(at_service(&store, "https://pictures.example.com/"), session("pat", "pictures-pat"), "a trailing slash is the same service");
}

#[test]
fn a_refresh_or_a_touch_never_changes_the_account_a_service_uses() {
    let (suite, _) = suite_with_storage();
    let pat = suite.store.sign_in_for_service(&person(PICTURES, "pat"), &token("pictures-pat"), NOW + 10).unwrap();
    suite.store.sign_in_for_service(&person(PICTURES, "kim"), &token("pictures-kim"), NOW + 20).unwrap();

    // An earlier build drops the choices before the refresh, and again after it.
    earlier_build(suite.dir.path(), |_| {});
    let refreshed = suite.store.update_token(&pat.id, pat.generation, &token("pictures-pat-2"), NOW + 30).unwrap();
    assert_eq!(refreshed.last_used, pat.last_used, "a refresh in the background is not a use");
    assert_eq!(suite.store.accounts().unwrap().get(&pat.id), Some(&refreshed), "the refresh answers with the row it wrote");
    assert_eq!(at_service(&suite.store, PICTURES), session("kim", "pictures-kim"));
    earlier_build(suite.dir.path(), |_| {});
    assert_eq!(at_service(&suite.store, PICTURES), session("kim", "pictures-kim"));

    suite.store.touch(&pat.id, NOW + 40).unwrap();
    assert_eq!(at_service(&suite.store, PICTURES), session("kim", "pictures-kim"));
    earlier_build(suite.dir.path(), |_| {});
    assert_eq!(at_service(&suite.store, PICTURES), session("kim", "pictures-kim"));
}

#[test]
fn a_token_refreshed_in_the_background_does_not_decide_the_account_a_sign_out_moves_to() {
    let (suite, _) = suite_with_storage();
    let pat = suite.store.sign_in_for_service(&person(PICTURES, "pat"), &token("pictures-pat"), NOW + 10).unwrap();
    suite.store.sign_in_for_service(&person(PICTURES, "kim"), &token("pictures-kim"), NOW + 20).unwrap();
    let lee = suite.store.sign_in_for_service(&person(PICTURES, "lee"), &token("pictures-lee"), NOW + 30).unwrap();
    suite.store.update_token(&pat.id, pat.generation, &token("pictures-pat-2"), NOW + 40).unwrap();
    suite.store.discard(&lee.id).unwrap();
    assert_eq!(at_service(&suite.store, PICTURES), session("kim", "pictures-kim"));
}

#[test]
fn a_touch_or_a_refresh_records_the_time_for_the_account_a_service_uses() {
    let (suite, storage) = suite_with_storage();
    let refreshed = suite.store.update_token(&storage.id, storage.generation, &token("storage-sam-2"), NOW + 30).unwrap();
    assert_eq!(refreshed.last_used, NOW + 30);
    suite.store.touch(&storage.id, NOW + 40).unwrap();
    assert_eq!(suite.store.accounts().unwrap().get(&storage.id).unwrap().last_used, NOW + 40);
    assert_eq!(suite.store.touch("nobody", NOW + 50).unwrap_err(), Error::Unknown("nobody".to_owned()));
}

// ---- a build from before the choices were kept per service ------------------

#[test]
fn a_file_from_an_earlier_build_answers_with_the_most_recently_used_account() {
    let (suite, _) = suite_with_storage();
    suite.store.sign_in_for_service(&person(PICTURES, "pat"), &token("pictures-pat"), NOW + 10).unwrap();
    let kim = suite.store.sign_in_for_service(&person(PICTURES, "kim"), &token("pictures-kim"), NOW + 20).unwrap();
    suite.store.set_active_for_service(&accounts::handle(PICTURES, "pat")).unwrap();

    // It signs storage in as somebody else. That write keeps every row and drops the choices.
    let mut alex = Account { last_used: NOW + 40, ..kim };
    alex.id = accounts::handle(STORAGE, "alex");
    alex.service = STORAGE.to_owned();
    alex.user = "alex".to_owned();
    suite.keychain.put(&alex.id, &token("storage-alex")).unwrap();
    earlier_build(suite.dir.path(), |file| {
        file.active = Some(alex.id.clone());
        file.accounts.push(alex.clone());
    });
    assert!(suite.store.accounts().unwrap().active_by_service.is_empty(), "the earlier build does not know the field");

    assert_eq!(at_service(&suite.store, PICTURES), session("pat", "pictures-pat"), "the switch counted as a use");
    assert_eq!(at_service(&suite.store, STORAGE), session("alex", "storage-alex"));
    assert_eq!(in_use(suite.store.shared()), session("alex", "storage-alex"));
}

/// An earlier build switches accounts by naming one in `active` and leaves its last use as it was.
#[test]
fn a_switch_made_by_an_earlier_build_is_the_account_its_service_uses() {
    let (suite, storage) = suite_with_storage();
    suite.store.sign_in(&person(STORAGE, "alex"), &token("storage-alex"), NOW + 10).unwrap();
    earlier_build(suite.dir.path(), |file| file.active = Some(storage.id.clone()));
    assert_eq!(in_use(suite.store.shared()), session("sam", "storage-sam"));
    assert_eq!(at_service(&suite.store, STORAGE), session("sam", "storage-sam"));

    // The next change here records it, and it outlasts the current account moving to another service.
    suite.store.sign_in(&person(PICTURES, "pat"), &token("pictures-pat"), NOW + 20).unwrap();
    assert_eq!(at_service(&suite.store, STORAGE), session("sam", "storage-sam"));
    earlier_build(suite.dir.path(), |_| {});
    assert_eq!(at_service(&suite.store, STORAGE), session("sam", "storage-sam"));
}

/// The account an earlier build switched to is the one in use before the next sign-in, so signing
/// out of that one returns to it.
#[test]
fn signing_out_returns_to_the_account_an_earlier_build_switched_to() {
    let (suite, storage) = suite_with_storage();
    suite.store.sign_in(&person(STORAGE, "alex"), &token("storage-alex"), NOW + 10).unwrap();
    earlier_build(suite.dir.path(), |file| file.active = Some(storage.id.clone()));
    let pat = suite.store.sign_in(&person(STORAGE, "pat"), &token("storage-pat"), NOW + 20).unwrap();
    suite.store.discard(&pat.id).unwrap();
    assert_eq!(at_service(&suite.store, STORAGE), session("sam", "storage-sam"));
    assert_eq!(in_use(suite.store.shared()), session("sam", "storage-sam"));
}

/// An earlier build that signs out of the current account makes the first row current, whichever
/// service that row is for.
#[test]
fn a_sign_out_by_an_earlier_build_leaves_the_other_service_on_its_account() {
    let (suite, storage) = suite_with_storage();
    suite.store.sign_in_for_service(&person(PICTURES, "pat"), &token("pictures-pat"), NOW + 10).unwrap();
    suite.store.sign_in_for_service(&person(PICTURES, "kim"), &token("pictures-kim"), NOW + 20).unwrap();
    earlier_build(suite.dir.path(), |file| {
        file.accounts.retain(|a| a.id != storage.id);
        file.active = file.accounts.first().map(|a| a.id.clone());
        file.tombstones.push(Tombstone { id: storage.id.clone(), generation: storage.generation + 1 });
    });
    assert_eq!(at_service(&suite.store, PICTURES), session("kim", "pictures-kim"));
    assert_eq!(at_service(&suite.store, STORAGE), None);
}

#[test]
fn an_earlier_build_reads_the_file_this_one_writes() {
    let (suite, storage) = suite_with_storage();
    let pat = suite.store.sign_in_for_service(&person(PICTURES, "pat"), &token("pictures-pat"), NOW + 10).unwrap();
    earlier_build(suite.dir.path(), |file| {
        assert_eq!(file.format, accounts::FORMAT);
        assert_eq!(file.active.as_deref(), Some(storage.id.as_str()), "it goes on using the storage account");
        assert!(file.accounts.contains(&pat), "it keeps the other service's account");
    });
}

#[test]
fn a_choice_that_names_another_services_account_is_not_followed() {
    let (suite, storage) = suite_with_storage();
    suite.store.sign_in_for_service(&person(PICTURES, "pat"), &token("pictures-pat"), NOW + 10).unwrap();
    let path = suite.store.path().unwrap();
    let mut list = suite.store.accounts().unwrap();
    list.active_by_service.insert(PICTURES.to_owned(), storage.id);
    accounts::write(&path, &list).unwrap();
    assert_eq!(at_service(&suite.store, PICTURES), session("pat", "pictures-pat"));

    list.active_by_service.insert(PICTURES.to_owned(), "vanished".to_owned());
    accounts::write(&path, &list).unwrap();
    assert_eq!(at_service(&suite.store, PICTURES), session("pat", "pictures-pat"));
}

// ---- storage that cannot be read --------------------------------------------

#[test]
fn an_unreadable_list_is_reported_and_neither_it_nor_the_keychain_is_changed() {
    let (suite, storage) = suite_with_storage();
    let path = suite.store.path().unwrap();
    std::fs::write(&path, b"this is not JSON").unwrap();

    assert!(matches!(suite.store.shared_for_service(STORAGE), Err(Error::Malformed(_))));
    let again = person(STORAGE, "sam");
    assert!(matches!(suite.store.sign_in_for_service(&again, &token("newer"), NOW + 10), Err(Error::Malformed(_))));
    assert!(matches!(suite.store.sign_in(&again, &token("newer"), NOW + 10), Err(Error::Malformed(_))));
    assert!(matches!(suite.store.set_active_for_service(&storage.id), Err(Error::Malformed(_))));
    assert!(matches!(suite.store.discard(&storage.id), Err(Error::Malformed(_))));

    assert_eq!(std::fs::read(&path).unwrap(), b"this is not JSON");
    assert_eq!(suite.keychain.get(&storage.id).unwrap(), Some(token("storage-sam")), "a refused sign-in leaves the earlier token");
}

/// The list can become unreadable after a sign-in has started. The read under the lock then refuses
/// it, still before the keychain is changed.
#[test]
fn a_list_that_becomes_unreadable_during_a_sign_in_leaves_the_earlier_token() {
    let (suite, storage) = suite_with_storage();
    let path = suite.store.path().unwrap();
    let refused = sign_in_while(&suite.store, &person(STORAGE, "sam"), &token("newer"), || {
        std::fs::write(&path, b"this is not JSON").unwrap();
    });
    assert!(matches!(refused, Err(Error::Malformed(_))), "{refused:?}");
    assert_eq!(suite.keychain.get(&storage.id).unwrap(), Some(token("storage-sam")));
}

/// A list this build can read and cannot write again: it is stored without line breaks, which every
/// write adds. A change that also touches the keychain is refused before it does.
#[test]
fn a_list_too_large_to_write_again_leaves_the_keychain_as_it_was() {
    let (suite, storage) = suite_with_storage();
    let path = suite.store.path().unwrap();
    let mut list = suite.store.accounts().unwrap();
    list.tombstones = (0..200).map(|n| Tombstone { id: format!("removed-{n}"), generation: 1 }).collect();
    list.accounts.push(Account { id: "large".to_owned(), service: PICTURES.to_owned(), ..Account::default() });
    let room = usize::try_from(accounts::MAX_BYTES).unwrap() - serde_json::to_vec(&list).unwrap().len();
    list.accounts[1].display = "x".repeat(room);
    let before = serde_json::to_vec(&list).unwrap();
    std::fs::write(&path, &before).unwrap();
    assert_eq!(suite.store.accounts().unwrap(), list, "the list can be read");

    let again = person(STORAGE, "sam");
    assert!(matches!(suite.store.sign_in_for_service(&again, &token("newer"), NOW + 10), Err(Error::Malformed(_))));
    assert!(matches!(suite.store.sign_in(&again, &token("newer"), NOW + 10), Err(Error::Malformed(_))));
    assert!(matches!(suite.store.update_token(&storage.id, storage.generation, &token("newer"), NOW + 10), Err(Error::Malformed(_))));
    assert!(matches!(suite.store.discard(&storage.id), Err(Error::Malformed(_))));

    assert_eq!(suite.keychain.get(&storage.id).unwrap(), Some(token("storage-sam")), "a refused change leaves the earlier token");
    assert_eq!(std::fs::read(&path).unwrap(), before);
}

#[test]
fn a_locked_keychain_is_reported_for_the_services_own_account() {
    let (suite, _) = suite_with_storage();
    let pat = suite.store.sign_in_for_service(&person(PICTURES, "pat"), &token("pictures-pat"), NOW + 10).unwrap();
    let locked = Store::at(Some(suite.dir.path().to_path_buf()), Memory::refusing("the keychain is locked"));
    match locked.shared_for_service(PICTURES).unwrap() {
        Shared::Unreadable { account, why } => {
            assert_eq!(account.id, pat.id);
            assert!(why.contains("locked"), "{why}");
        }
        other => panic!("expected an unreadable session, got {other:?}"),
    }
}

/// A keychain whose entries hold bytes that are not text: every read fails until a write replaces
/// the entry. [`reads_as_token`] answers for it as it does for the platform's keychain.
#[derive(Clone, Default)]
pub(crate) struct NotText {
    pub(crate) written: Memory,
}

impl TokenStore for NotText {
    fn available(&self) -> Result<(), String> {
        self.written.available()
    }
    fn get(&self, handle: &str) -> Result<Option<Secret>, String> {
        match self.written.get(handle)? {
            Some(token) => Ok(Some(token)),
            None => Err("Password data is not valid UTF-8".to_owned()),
        }
    }
    fn holds_token(&self, handle: &str) -> Result<bool, String> {
        let not_text = || keyring::Error::BadEncoding(vec![0xff]);
        reads_as_token(self.written.get(handle)?.ok_or_else(not_text))
    }
    fn put(&self, handle: &str, token: &Secret) -> Result<(), String> {
        self.written.put(handle, token)
    }
    fn remove(&self, handle: &str) -> Result<(), String> {
        self.written.remove(handle)
    }
}

/// Signing in again is how a person repairs an entry that cannot be read.
#[test]
fn signing_in_again_replaces_a_keychain_entry_that_is_not_text() {
    type SignIn = fn(&Store<NotText>, &NewAccount, &Secret, i64) -> Result<Account, Error>;
    let sign_ins: [SignIn; 2] = [Store::sign_in, Store::sign_in_for_service];
    for sign_in in sign_ins {
        let (suite, storage) = suite_with_storage();
        let path = suite.store.path().unwrap();
        let keychain = NotText::default();
        let store = Store::at(Some(suite.dir.path().to_path_buf()), keychain.clone());
        assert!(matches!(store.shared_for_service(STORAGE), Ok(Shared::Unreadable { .. })));
        let again = person(STORAGE, "sam");

        let before = std::fs::read(&path).unwrap();
        std::fs::write(&path, b"this is not JSON").unwrap();
        assert!(matches!(sign_in(&store, &again, &token("newer"), NOW + 10), Err(Error::Malformed(_))));
        assert_eq!(keychain.written.count(), 0, "an unreadable list still refuses the sign-in before the keychain is changed");
        std::fs::write(&path, &before).unwrap();

        let account = sign_in(&store, &again, &token("newer"), NOW + 10).unwrap();
        assert_eq!(account.id, storage.id);
        assert_eq!(at_service(&store, STORAGE), session("sam", "newer"));
    }
}

/// A person who dismisses the keychain's question is not asked again by the write, which holds the
/// accounts lock: a refused read is an error, unlike an entry whose bytes are not a token.
#[test]
fn a_refused_read_is_an_error_and_bytes_that_are_not_a_token_are_none() {
    let refused = || Box::new(std::io::Error::other("the person said no"));
    assert_eq!(reads_as_token(Ok(token("earlier"))), Ok(true));
    assert_eq!(reads_as_token(Err(keyring::Error::NoEntry)), Ok(false));
    assert_eq!(reads_as_token(Err(keyring::Error::BadEncoding(vec![0xff]))), Ok(false));
    assert_eq!(reads_as_token(Err(keyring::Error::BadDataFormat(vec![0xff], refused()))), Ok(false));
    assert!(reads_as_token(Err(keyring::Error::NoStorageAccess(refused()))).is_err());
    assert!(reads_as_token(Err(keyring::Error::PlatformFailure(refused()))).is_err());
}

/// A keychain that lets an entry be read and refuses to store one.
struct ReadOnly(Memory);

impl TokenStore for ReadOnly {
    fn available(&self) -> Result<(), String> {
        self.0.available()
    }
    fn get(&self, handle: &str) -> Result<Option<Secret>, String> {
        self.0.get(handle)
    }
    fn put(&self, _: &str, _: &Secret) -> Result<(), String> {
        Err("the keychain is read-only".to_owned())
    }
    fn remove(&self, handle: &str) -> Result<(), String> {
        self.0.remove(handle)
    }
}

#[test]
fn a_sign_in_the_keychain_refuses_to_store_fails_and_leaves_the_list() {
    let (suite, _) = suite_with_storage();
    let before = std::fs::read(suite.store.path().unwrap()).unwrap();
    let store = Store::at(Some(suite.dir.path().to_path_buf()), ReadOnly(suite.keychain.clone()));
    let again = person(STORAGE, "sam");
    assert!(matches!(store.sign_in(&again, &token("newer"), NOW + 10), Err(Error::Keychain(_))));
    assert!(matches!(store.sign_in_for_service(&again, &token("newer"), NOW + 10), Err(Error::Keychain(_))));
    assert_eq!(std::fs::read(suite.store.path().unwrap()).unwrap(), before);
}

#[test]
fn an_isolated_store_offers_no_service_an_account() {
    let store: Store<Memory> = Store::at(None, Memory::new());
    assert_eq!(at_service(&store, PICTURES), None);
    assert_eq!(store.sign_in_for_service(&person(PICTURES, "pat"), &token("pictures-pat"), NOW).unwrap_err(), Error::Isolated);
    assert_eq!(store.set_active_for_service("anybody").unwrap_err(), Error::Isolated);
}

// ---- what a caller may name -------------------------------------------------

#[test]
fn a_service_no_token_may_go_to_and_an_empty_user_are_refused() {
    let (suite, _) = suite_with_storage();
    let before = std::fs::read(suite.store.path().unwrap()).unwrap();
    for bad in [person("http://pictures.lan:8080", "pat"), person("", "pat"), person(PICTURES, " ")] {
        let refused = suite.store.sign_in_for_service(&bad, &token("pictures-pat"), NOW + 10);
        assert!(matches!(refused, Err(Error::InvalidAccount(_))), "{bad:?}: {refused:?}");
    }
    assert!(matches!(suite.store.shared_for_service("http://pictures.lan:8080"), Err(Error::InvalidAccount(_))));
    assert_eq!(suite.keychain.count(), 1, "a refused sign-in stores no token");
    assert_eq!(std::fs::read(suite.store.path().unwrap()).unwrap(), before);
}

#[test]
fn switching_to_an_account_that_is_not_on_the_list_changes_nothing() {
    let (suite, _) = suite_with_storage();
    let before = std::fs::read(suite.store.path().unwrap()).unwrap();
    assert_eq!(suite.store.set_active_for_service("nobody").unwrap_err(), Error::Unknown("nobody".to_owned()));
    assert_eq!(std::fs::read(suite.store.path().unwrap()).unwrap(), before);
}

// ---- two applications at once -----------------------------------------------

/// Signs `new` in for its service on `store`, and runs `meanwhile` to completion after that sign-in
/// has started and before it takes the accounts lock.
fn sign_in_while(store: &Store<Memory>, new: &NewAccount, secret: &Secret, meanwhile: impl FnOnce()) -> Result<Account, Error> {
    std::thread::scope(|scope| {
        let gate = store.arm_race_hook();
        let sign_in = scope.spawn(|| store.sign_in_for_service(new, secret, NOW + 10));
        gate.arrived.recv().unwrap();
        meanwhile();
        gate.go.send(()).unwrap();
        sign_in.join().unwrap()
    })
}

#[test]
fn two_applications_signing_in_to_two_services_at_once_keep_both_choices() {
    let dir = tempfile::tempdir().unwrap();
    let keychain = Memory::new();
    let racing = Store::at(Some(dir.path().to_path_buf()), keychain.clone());
    let pat = sign_in_while(&racing, &person(PICTURES, "pat"), &token("pictures-pat"), || {
        let other = Store::at(Some(dir.path().to_path_buf()), keychain.clone());
        other.sign_in_for_service(&person(STORAGE, "sam"), &token("other"), NOW).unwrap();
    })
    .unwrap();

    let list: Accounts = racing.accounts().unwrap();
    assert_eq!(list.accounts.len(), 2);
    assert_eq!(list.active_by_service.get(PICTURES), Some(&pat.id));
    assert_eq!(list.active_by_service.get(STORAGE), Some(&accounts::handle(STORAGE, "sam")));
    assert_eq!(at_service(&racing, STORAGE), session("sam", "other"));
    assert_eq!(at_service(&racing, PICTURES), session("pat", "pictures-pat"));
}
