//! Tests of stores that change one suite folder at the same moment, from two threads and from two
//! processes.
//!
//! Every call that competes for the accounts lock runs in [`unhurried`], so these tests check what
//! is on file and do not depend on how fast the computer is. `lock::tests` covers the time limit.
//! The operating system releases the lock of a process that ends, so a helper process that fails
//! does not keep the other one waiting. A test that hangs fails after [`HANG`], and a helper
//! process that hangs ends after [`HELPER_HANG`].

use std::process::{Command, Stdio};
use std::sync::{Arc, Barrier};
use std::time::Duration;

use craft_testkit::with_deadline;

use crate::{Memory, NewAccount, Secret, Store, lock};

const SERVICE: &str = "https://craft.example.com";
const NOW: i64 = 1_760_000_000;

/// When a test that has not ended counts as hung. The tests take seconds.
const HANG: Duration = Duration::from_secs(600);
/// [`HANG`] for a helper process, shorter so that the helper ends and reports before its test does.
const HELPER_HANG: Duration = Duration::from_secs(480);

fn acct(user: &str) -> NewAccount {
    NewAccount { service: SERVICE.to_owned(), user: user.to_owned(), display: user.to_owned(), email: None, linked: true }
}

fn tok(s: &str) -> Secret {
    Secret::new(s.to_owned())
}

/// Runs `f`, whose waits for the accounts lock on this thread last as long as another holds it.
fn unhurried<T>(f: impl FnOnce() -> T) -> T {
    lock::with_timeout(None, f)
}

/// App A refreshes X while app B signs in Y, on threads that start at the same moment.
/// `update_token` reads the list again under the lock before it writes, so Y's row stays whichever
/// thread comes first.
#[test]
fn refresh_racing_another_sign_in_does_not_lose_that_row() {
    with_deadline(HANG, "a refresh racing a sign-in", || {
        let dir = tempfile::tempdir().unwrap();
        let keychain = Memory::new();
        let app_a = Store::at(Some(dir.path().to_owned()), keychain.clone());
        let app_b = Store::at(Some(dir.path().to_owned()), keychain.clone());

        let x = app_a.sign_in(&acct("x"), &tok("x1"), NOW).unwrap();

        let start = Arc::new(Barrier::new(2));
        let (a_start, b_start) = (start.clone(), start);
        let a_id = x.id.clone();
        let a = std::thread::spawn(move || {
            a_start.wait();
            unhurried(|| app_a.update_token(&a_id, x.generation, &tok("x2"), NOW + 1))
        });
        let b = std::thread::spawn(move || {
            b_start.wait();
            unhurried(|| app_b.sign_in(&acct("y"), &tok("y1"), NOW))
        });
        a.join().unwrap().unwrap();
        let y = b.join().unwrap().unwrap();

        let list = Store::at(Some(dir.path().to_owned()), Memory::new()).accounts().unwrap();
        let ids: Vec<_> = list.accounts.iter().map(|a| a.user.clone()).collect();
        assert!(
            list.get(&y.id).is_some(),
            "Y signed in successfully but its row is gone after X's refresh: accounts on file = {ids:?}, \
         Y token in keychain = {}",
            keychain.has(&y.id)
        );
    });
}

/// Two threads with separate `Store`s over one folder, as two applications have, each sign in their
/// own account. Every sign-in succeeds and is on the list afterwards.
#[test]
fn concurrent_sign_ins_from_two_threads_lose_no_rows() {
    with_deadline(HANG, "sign-ins from two threads", || {
        let rounds = 200;
        let (mut lost, mut failed) = (0, 0);
        let mut examples = Vec::new();
        for round in 0..rounds {
            let dir = tempfile::tempdir().unwrap();
            let keychain = Memory::new();
            let start = Arc::new(Barrier::new(2));
            let handles: Vec<_> = ["a", "b"]
                .into_iter()
                .map(|who| {
                    let (path, kc, start) = (dir.path().to_owned(), keychain.clone(), start.clone());
                    std::thread::spawn(move || {
                        let store = Store::at(Some(path), kc);
                        start.wait();
                        unhurried(|| store.sign_in(&acct(&format!("{who}-{round}")), &tok(who), NOW))
                    })
                })
                .collect();
            let results: Vec<_> = handles.into_iter().map(|h| h.join().unwrap()).collect();
            let list = Store::at(Some(dir.path().to_owned()), Memory::new()).accounts().unwrap();
            for r in &results {
                match r {
                    Ok(a) if list.get(&a.id).is_none() => {
                        lost += 1;
                        if examples.len() < 3 {
                            examples.push(format!("round {round}: sign_in Ok but row missing ({} of 2 rows on file)", list.accounts.len()));
                        }
                    }
                    Ok(_) => {}
                    Err(e) => {
                        failed += 1;
                        if examples.len() < 3 {
                            examples.push(format!("round {round}: sign_in Err({e})"));
                        }
                    }
                }
            }
        }
        assert!(
            lost == 0 && failed == 0,
            "{rounds} rounds x 2 concurrent sign-ins: {lost} Ok sign-ins lost their row, {failed} sign-ins failed; e.g. {examples:#?}"
        );
    });
}

/// The name of [`concurrent_sign_in_helper`] in this test binary.
const HELPER: &str = "race_tests::concurrent_sign_in_helper";

/// Helper for the two-process case below: when REVIEW_DIR is set, sign in REVIEW_N accounts named
/// REVIEW_WHO-i into that folder. Does nothing in a normal run.
#[test]
fn concurrent_sign_in_helper() {
    let (Ok(dir), Ok(who)) = (std::env::var("REVIEW_DIR"), std::env::var("REVIEW_WHO")) else { return };
    let n: usize = std::env::var("REVIEW_N").ok().and_then(|n| n.parse().ok()).unwrap_or(100);
    with_deadline(HELPER_HANG, "the sign-ins of one process", move || {
        let store = Store::at(Some(dir.into()), Memory::new());
        for i in 0..n {
            unhurried(|| store.sign_in(&acct(&format!("{who}-{i}")), &tok(&who), NOW)).unwrap();
        }
    });
}

/// Two processes, each this test binary run again as the helper above, sign in 100 accounts each
/// into one folder. All 200 rows are on file afterwards.
#[test]
fn concurrent_sign_ins_from_two_processes_lose_no_rows() {
    if std::env::var("REVIEW_DIR").is_ok() {
        return;
    }
    with_deadline(HANG, "sign-ins from two processes", || {
        let dir = tempfile::tempdir().unwrap();
        let exe = std::env::current_exe().unwrap();
        let children: Vec<_> = ["p", "q"]
            .into_iter()
            .map(|who| {
                Command::new(&exe)
                    .args(["--exact", HELPER, "--test-threads=1"])
                    .env("REVIEW_DIR", dir.path())
                    .env("REVIEW_WHO", who)
                    .env("REVIEW_N", "100")
                    .stdout(Stdio::piped())
                    .spawn()
                    .unwrap()
            })
            .collect();
        let ended: Vec<_> = children.into_iter().map(|c| c.wait_with_output().unwrap()).collect();
        for helper in ended {
            let said = String::from_utf8_lossy(&helper.stdout);
            assert!(helper.status.success(), "a helper process failed a sign_in: {said}");
            // A name that matches no test also ends with success.
            assert!(said.contains("1 passed"), "the helper process did not run {HELPER}: {said}");
        }
        let list = Store::at(Some(dir.path().to_owned()), Memory::new()).accounts().unwrap();
        assert_eq!(
            list.accounts.len(),
            200,
            "two processes each completed 100 successful sign_in calls, but only {} rows are on file",
            list.accounts.len()
        );
    });
}

/// App A refreshes X's token while app B signs X out (`discard`), on threads that start at the same
/// moment. The removal wins whichever comes first (RFC-0025 lifecycle guarantee 2): neither the row
/// nor the keychain entry comes back.
#[test]
fn refresh_racing_discard_resurrects_nothing() {
    with_deadline(HANG, "a refresh racing a sign-out", || {
        let dir = tempfile::tempdir().unwrap();
        let keychain = Memory::new();
        let app_a = Store::at(Some(dir.path().to_owned()), keychain.clone());
        let app_b = Store::at(Some(dir.path().to_owned()), keychain.clone());

        let x = app_a.sign_in(&acct("x"), &tok("x-session-1"), NOW).unwrap();

        let start = Arc::new(Barrier::new(2));
        let (a_start, b_start) = (start.clone(), start);
        let a_id = x.id.clone();
        let a = std::thread::spawn(move || {
            a_start.wait();
            unhurried(|| app_a.update_token(&a_id, x.generation, &tok("x-session-1-refreshed"), NOW + 1))
        });
        let b_id = x.id.clone();
        let b = std::thread::spawn(move || {
            b_start.wait();
            unhurried(|| app_b.discard(&b_id))
        });
        let refreshed = a.join().unwrap();
        b.join().unwrap().unwrap();

        let after = Store::at(Some(dir.path().to_owned()), Memory::new()).accounts().unwrap();
        let row_back = after.get(&x.id).is_some();
        let token_back = keychain.has(&x.id);
        assert!(
            !row_back && !token_back,
            "sign-out (discard) must win over an in-flight refresh; instead update_token returned {:?}, \
         row present after discard = {row_back}, keychain entry present after discard = {token_back}",
            refreshed.as_ref().map(|a| a.generation)
        );
    });
}
