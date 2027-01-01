use crate::fake::{Fake, LOGOUT, SESSION, cut_off};
use crate::stores::{Lock, RacedStore, RefusingStore, TestStore, TwoStores};
use craft_artcraft_account::{ErrorKind, SignInStore};
use std::sync::Arc;
use std::sync::atomic::Ordering;

const EARLIER: &str = "needle-earlier";
const NEWER: &str = "needle-newer";

#[test]
fn a_save_that_cannot_be_read_back_puts_the_store_back() {
    let (once, always) = ([false, true], [false, true, true, true, true]);
    let cases = [(None, &once[..]), (None, &always[..]), (Some(EARLIER), &once[..]), (Some(EARLIER), &always[..])];
    for (earlier, reads) in cases {
        let fake = Fake::new();
        let store = TestStore::holding(earlier).reads(reads);
        let failed = fake.sign_in().unwrap().confirm(&store).unwrap_err();
        assert!(!failed.error.message.contains("needle"));
        assert!(failed.still_open.is_none() && failed.not_restored.is_none());
        assert_eq!(store.held().as_deref(), earlier);
        // Only the new session is ended.
        assert!(!fake.session_open());
        assert_eq!(fake.ended(), [SESSION]);
    }
}

#[test]
fn a_session_that_is_neither_saved_nor_ended_is_not_left_in_the_store() {
    let fake = Fake::new().without_sign_out();
    let store = TestStore::holding(None).reads(&[false, true, true]);
    let failed = fake.sign_in().unwrap().confirm(&store).unwrap_err();
    assert!(failed.still_open.is_some());
    assert!(fake.session_open());
    assert_eq!(store.held(), None);
}

#[test]
fn nothing_is_written_to_a_store_that_cannot_be_read() {
    let fake = Fake::new();
    // A write would be refused with another outcome: the store could not be put back.
    let store = TestStore::holding(Some(EARLIER)).reads(&[true]).writes(&[true, true]);
    let failed = fake.sign_in().unwrap().confirm(&store).unwrap_err();
    // The store's own message names the session it holds, which nobody has read yet.
    assert_eq!(failed.error.kind, ErrorKind::Storage);
    assert!(!format!("{failed:?}").contains("needle"));
    assert!(failed.not_restored.is_none());
    assert_eq!(store.writes_left(), 2);
    assert_eq!(store.held().as_deref(), Some(EARLIER));
    assert!(!fake.session_open());
}

#[test]
fn nothing_is_written_to_a_store_that_cannot_be_locked() {
    for (lock, kind) in [(Lock::Refuses, ErrorKind::Storage), (Lock::Skips, ErrorKind::Internal)] {
        let fake = Fake::new();
        let mut store = TestStore::holding(Some(EARLIER));
        store.lock = lock;
        let failed = fake.sign_in().unwrap().confirm(&store).unwrap_err();
        assert_eq!(failed.error.kind, kind);
        assert!(!format!("{failed:?}").contains("needle"));
        assert!(failed.not_restored.is_none());
        assert_eq!(store.held().as_deref(), Some(EARLIER));
        assert_eq!(fake.ended(), [SESSION]);
    }
}

#[test]
fn a_store_that_cannot_be_put_back_is_reported() {
    // The store shows what it holds, or lets nobody look.
    let cases = [(&[false, true][..], [false, true, true]), (&[false, true, true, true, true][..], [false, false, true])];
    for (reads, writes) in cases {
        let fake = Fake::new();
        let store = TestStore::holding(Some(EARLIER)).reads(reads).writes(&writes);
        let failed = fake.sign_in().unwrap().confirm(&store).unwrap_err();
        assert!(!format!("{failed:?}").contains("needle"));
        // The new session is ended. The earlier one is given back, and not ended without asking.
        assert_eq!(fake.ended(), [SESSION]);
        let lost = failed.not_restored.unwrap();
        lost.earlier.unwrap().end().unwrap();
        assert_eq!(fake.ended(), [SESSION, EARLIER]);
    }
}

#[test]
fn an_earlier_session_that_is_back_in_the_store_is_not_offered_for_ending() {
    let fake = Fake::new();
    let store = TestStore::holding(Some(EARLIER)).reads(&[false, true]).writes(&[false, true]);
    let failed = fake.sign_in().unwrap().confirm(&store).unwrap_err();
    assert_eq!(store.held().as_deref(), Some(EARLIER));
    // The removal was refused, so a copy could be left elsewhere.
    assert!(failed.not_restored.unwrap().earlier.is_none());
}

#[test]
fn a_save_that_leaves_an_older_session_in_use_fails() {
    let fake = Fake::new();
    let mut store = TestStore::holding(None);
    store.shadow = Some(EARLIER);
    let failed = fake.sign_in().unwrap().confirm(&store).unwrap_err();
    assert!(failed.not_restored.is_none());
    // The hidden place keeps no ended session and gets no copy of the one in use.
    assert_eq!(store.held(), None);
    assert_eq!(fake.ended(), [SESSION]);
}

#[test]
fn a_session_saved_behind_the_earlier_one_is_removed() {
    let fake = Fake::new();
    let first = Arc::new(TestStore::holding(Some(EARLIER)).writes(&[true]));
    let second = Arc::new(TestStore::default());
    let store = TwoStores(Arc::clone(&first), Arc::clone(&second));
    let failed = fake.sign_in().unwrap().confirm(&store).unwrap_err();
    assert!(failed.not_restored.is_none());
    assert_eq!(first.held().as_deref(), Some(EARLIER));
    assert_eq!(second.held(), None);
}

#[test]
fn a_refused_save_does_not_remove_the_earlier_session() {
    let fake = Fake::new();
    let store = TestStore::holding(Some(EARLIER)).reads(&[false, true, true, true]).writes(&[true, false, true]);
    let failed = fake.sign_in().unwrap().confirm(&store).unwrap_err();
    assert!(!failed.error.message.contains("needle"));
    assert!(failed.not_restored.is_none());
    assert_eq!(store.held().as_deref(), Some(EARLIER));
}

#[test]
fn an_earlier_session_that_a_failed_write_removed_is_put_back() {
    let fake = Fake::new();
    let store = TestStore::holding(Some(EARLIER));
    store.loses_next.store(true, Ordering::SeqCst);
    let failed = fake.sign_in().unwrap().confirm(&store).unwrap_err();
    assert!(failed.not_restored.is_none());
    assert_eq!(store.held().as_deref(), Some(EARLIER));
    assert_eq!(fake.ended(), [SESSION]);
}

#[test]
fn an_earlier_value_that_is_not_a_session_is_put_back_too() {
    let fake = Fake::new();
    let store = TestStore::holding(Some("needle damaged")).reads(&[false, true]);
    let failed = fake.sign_in().unwrap().confirm(&store).unwrap_err();
    assert!(failed.not_restored.is_none());
    assert_eq!(store.held().as_deref(), Some("needle damaged"));

    // A sign-in that works replaces it, and there is no session to end.
    let saved = Fake::new().sign_in().unwrap().confirm(&store).unwrap();
    assert!(saved.replaced.is_none());
    assert_eq!(store.held().as_deref(), Some(SESSION));
}

#[test]
fn a_sign_in_from_another_app_while_a_failed_save_is_undone_stays() {
    for earlier in [None, Some(EARLIER)] {
        let fake = Fake::new();
        let store = RacedStore::holding(earlier, NEWER);
        fake.sign_in().unwrap().confirm(&store).unwrap_err();
        assert_eq!(store.held().as_deref(), Some(NEWER));
        assert_eq!(fake.ended(), [SESSION]);
    }
}

#[test]
fn a_session_an_app_without_the_lock_saved_meanwhile_stays() {
    for earlier in [None, Some(EARLIER)] {
        let fake = Fake::new();
        let mut store = TestStore::holding(earlier).writes(&[false, true]);
        store.other_app = Some(NEWER);
        let failed = fake.sign_in().unwrap().confirm(&store).unwrap_err();
        assert_eq!(store.held().as_deref(), Some(NEWER));
        // One write, and none to put anything back.
        assert_eq!(store.writes_left(), 1);
        assert_eq!(fake.ended(), [SESSION]);
        // The earlier session is no longer saved anywhere, so it is given back.
        let lost = failed.not_restored.and_then(|lost| lost.earlier);
        assert_eq!(lost.is_some(), earlier.is_some());
    }
}

#[test]
fn a_replaced_session_is_ended_after_the_new_one_is_saved() {
    let store = TestStore::holding(Some(EARLIER));
    let fake = Fake::new();
    let saved = fake.sign_in().unwrap().confirm(&store).unwrap();
    assert!(saved.replaced.is_none());
    assert_eq!(saved.account.username, "mira");
    assert_eq!(store.get().unwrap().unwrap().account, saved.account);
    assert_eq!(fake.ended(), [EARLIER]);
    assert!(fake.session_open());
    assert_eq!(store.held().as_deref(), Some(SESSION));

    // The same session again replaces nothing, so nothing is ended.
    let fake = Fake::new();
    let saved = fake.sign_in().unwrap().confirm(&store).unwrap();
    assert!(saved.replaced.is_none());
    assert!(fake.ended().is_empty());
}

#[test]
fn a_replaced_session_that_cannot_be_ended_is_given_back() {
    let fake = Fake::new().without_sign_out();
    let store = TestStore::holding(Some(EARLIER));
    let saved = fake.sign_in().unwrap().confirm(&store).unwrap();
    assert!(!format!("{saved:?}").contains("needle"));
    assert_eq!(store.held().as_deref(), Some(SESSION));
    assert!(fake.ended().is_empty());
    saved.replaced.unwrap().end().unwrap();
    assert_eq!(fake.ended(), [EARLIER]);
    assert!(fake.session_open());
}

#[test]
fn a_failed_save_ends_the_session() {
    let fake = Fake::new();
    let found = fake.sign_in().unwrap();
    assert!(fake.session_open());
    let failed = found.confirm(&RefusingStore).unwrap_err();
    assert!(failed.error.message.contains("could not store"));
    assert!(!failed.error.message.contains(SESSION));
    assert!(failed.still_open.is_none() && failed.not_restored.is_none());
    assert!(!fake.session_open());
}

#[test]
fn a_failed_save_that_cannot_be_ended_says_so() {
    let fake = Fake::new().without_sign_out();
    let failed = fake.sign_in().unwrap().confirm(&RefusingStore).unwrap_err();
    assert!(fake.session_open());
    failed.still_open.unwrap().end().unwrap();
    assert!(!fake.session_open());
}

#[test]
fn an_account_that_is_not_theirs_is_ended() {
    let fake = Fake::new();
    fake.sign_in().unwrap().reject().unwrap();
    assert!(!fake.session_open());

    // Closing the question without an answer does the same.
    let fake = Fake::new();
    drop(fake.sign_in().unwrap());
    assert!(!fake.session_open());
}

#[test]
fn closing_the_question_makes_one_attempt_and_rejecting_reports_a_failure() {
    let fake = Fake::new().then(LOGOUT, cut_off);
    drop(fake.sign_in().unwrap());
    assert_eq!(fake.asked(LOGOUT), 1);
    assert!(fake.session_open());

    let fake = Fake::new().without_sign_out();
    let open = fake.sign_in().unwrap().reject().unwrap_err();
    assert_eq!(open.error().kind, ErrorKind::Network);
    assert_eq!(fake.asked(LOGOUT), 3);
}
