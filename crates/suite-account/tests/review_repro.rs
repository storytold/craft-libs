//! Conformance tests for `craft-suite-account` (PR #665), adapted from the maintainer's review
//! reproduction gist for this crate (skylartaylor, rev `2e9c84f`). Each test asserts the behaviour
//! the crate's docs and RFC-0025 promise.
//!
//! The tests with two threads or two processes that compete for the accounts lock are in
//! `src/race_tests.rs`, where a wait for the lock can have no time limit.
//!
//! Not adapted here: the gist's `review_h2_forget_during_refresh_is_undone`. `forget` is, by
//! RFC-0025's "Cross-app lifecycle guarantees" (point 4), a deliberately generation-agnostic,
//! keychain-only, local operation. It does not read or write the accounts list at all, so nothing
//! in a locked read-change-write over that list can observe it racing a refresh. Fixing that
//! interleaving would mean giving `forget` list/generation semantics it does not have today, a
//! broader behaviour change than the three gates this PR closes (see the PR comment).

use craft_suite_account::{Error, Memory, NewAccount, Secret, Store, TokenStore};

const SERVICE: &str = "https://craft.example.com";
const NOW: i64 = 1_760_000_000;

fn acct(user: &str) -> NewAccount {
    NewAccount { service: SERVICE.to_owned(), user: user.to_owned(), display: user.to_owned(), email: None, linked: true }
}

fn tok(s: &str) -> Secret {
    Secret::new(s.to_owned())
}

// ---- gate: generations monotonic across removal and re-add -----------------

/// The gate's named case "stale-refresh-after-discard-and-re-add": a refresh that started under
/// session 1 lands after the account was discarded and signed in again (session 2). Generations
/// monotonic across removal and re-add means the re-added row never restarts at 0, so the stale
/// refresh is refused and session 2's token survives.
#[test]
fn stale_refresh_after_discard_and_re_add_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let keychain = Memory::new();
    let store = Store::at(Some(dir.path().to_owned()), keychain.clone());

    let s1 = store.sign_in(&acct("x"), &tok("session-1"), NOW).unwrap();
    let seen_generation = s1.generation; // a refresher reads this, then goes to the network
    store.discard(&s1.id).unwrap(); // the person signs out ...
    let s2 = store.sign_in(&acct("x"), &tok("session-2"), NOW + 10).unwrap(); // ... and back in

    let stale = store.update_token(&s1.id, seen_generation, &tok("session-1-refreshed"), NOW + 20);
    let now_token = keychain.get(&s1.id).unwrap().map(|t| t.expose().to_owned());
    assert_eq!(
        stale,
        Err(Error::StaleGeneration { id: s1.id.clone(), expected: seen_generation, current: s2.generation }),
        "refresh from the discarded session (generation {seen_generation}) must be refused as stale, \
         never Unknown: re-added session has generation {}; keychain now holds {:?}",
        s2.generation,
        now_token
    );
    assert_eq!(now_token, Some("session-2".to_owned()), "session 2's token must survive the stale refresh");
}

/// The gate's named case "re-add-continues-generation": removing an account and signing it back in
/// must never restart its generation at 0. One bump for the tombstone the removal leaves, one for
/// the sign-in that follows it.
#[test]
fn re_add_continues_generation_past_the_tombstone() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::at(Some(dir.path().to_owned()), Memory::new());

    let s1 = store.sign_in(&acct("x"), &tok("session-1"), NOW).unwrap();
    assert_eq!(s1.generation, 0);
    store.discard(&s1.id).unwrap();
    let s2 = store.sign_in(&acct("x"), &tok("session-2"), NOW + 10).unwrap();

    assert_eq!(s2.id, s1.id, "the same deployment and subject is the same handle");
    assert!(
        s2.generation > s1.generation,
        "the re-added session's generation must be ahead of the discarded one, never restarting at 0: {} vs {}",
        s2.generation,
        s1.generation
    );
    assert_eq!(s2.generation, s1.generation + 2, "one bump for the tombstone, one for the sign-in");

    // A third sign-in should continue on from there rather than from the tombstone again.
    let s3 = store.sign_in(&acct("x"), &tok("session-3"), NOW + 20).unwrap();
    assert_eq!(s3.generation, s2.generation + 1);
}

// ---- gate: defined partial-failure recovery ---------------------------------

/// RFC-0025 guarantee 1: a partial failure leaves a state the next reader detects and repairs,
/// never a silent mismatch. Simulates the window `update_token` opens between writing the
/// refreshed token to the keychain and committing the matching generation bump to the list (see
/// the crate's module docs, "Concurrent mutations and partial-failure recovery"): the token store
/// receives the refreshed token directly, standing in for a crash right after that write and
/// before the list commit. The list is then one generation behind a keychain token that is already
/// the newer one. The next `update_token` against that same, still-current generation must still
/// succeed and bring both back into step, rather than getting stuck re-reporting the mismatch.
#[test]
fn torn_state_between_the_keychain_write_and_the_generation_commit_recovers() {
    let dir = tempfile::tempdir().unwrap();
    let keychain = Memory::new();
    let store = Store::at(Some(dir.path().to_owned()), keychain.clone());

    let account = store.sign_in(&acct("x"), &tok("session-1"), NOW).unwrap();

    // Stand in for the crash: the keychain already holds the refreshed token, but the list was
    // never told, so it still shows the old generation.
    keychain.put(&account.id, &tok("session-1-refreshed")).unwrap();
    match store.shared() {
        craft_suite_account::Shared::Session { token, .. } => {
            assert_eq!(token, tok("session-1-refreshed"), "the torn state is detectable: the keychain is already ahead of the list");
        }
        other => panic!("expected a session, got {other:?}"),
    }

    // The next legitimate refresh, made against the generation the list still shows, must still
    // go through and bring both back into step.
    let recovered = store.update_token(&account.id, account.generation, &tok("session-2"), NOW + 30).unwrap();
    assert_eq!(recovered.generation, account.generation + 1);
    match store.shared() {
        craft_suite_account::Shared::Session { token, .. } => assert_eq!(token, tok("session-2")),
        other => panic!("expected a session, got {other:?}"),
    }
}
