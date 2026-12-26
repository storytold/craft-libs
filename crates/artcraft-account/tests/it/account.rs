use crate::fake::{CHECK, CREDITS, Fake, LOGOUT, SESSION, cut_off, json, status};
use crate::server::{Reply, Server};
use crate::stores::{Lock, TestStore};
use craft_artcraft_account::{AccountConfig, ArtCraftAccount, Error, ErrorKind, Session, SessionCheck, WebPage};
use std::sync::Arc;
use std::time::Duration;

fn saved() -> TestStore {
    TestStore::holding(Some(SESSION))
}

fn session() -> Session {
    Session::load(&saved()).unwrap().unwrap()
}

#[test]
fn a_check_tells_signed_in_signed_out_and_unknown_apart() {
    let fake = Fake::new()
        .then(CHECK, || json(r#"{"success":true,"logged_in":false,"user":null}"#))
        .then(CHECK, || status(401))
        .then(CHECK, || status(500))
        .then(CHECK, || json(r#"{"success":true,"logged_in":true,"user":null}"#))
        .then(CHECK, || json(r#"{"success":true}"#));
    let check = || fake.account.check_session(&session());
    assert_eq!(check(), Ok(SessionCheck::SignedOut));
    assert_eq!(check(), Ok(SessionCheck::NotAccepted));
    // No usable answer is an error, so nobody is signed out by a server fault.
    for _ in 0..3 {
        assert_eq!(check().unwrap_err().kind, ErrorKind::Provider);
    }
    let Ok(SessionCheck::SignedIn(account)) = check() else {
        panic!("signed in");
    };
    assert_eq!((account.id.as_str(), account.username.as_str()), ("user_1", "mira"));
}

#[test]
fn the_balance_is_read_and_never_guessed() {
    let fake = Fake::new();
    let credits = fake.account.credits(&session()).unwrap();
    assert_eq!((credits.free, credits.monthly, credits.banked), (0, 312, 200));
    assert_eq!(credits.total, 512);

    let fake = Fake::new()
        .then(CREDITS, || status(401))
        .then(CREDITS, || json(r#"{"success":true,"monthly_credits":3}"#))
        .then(CREDITS, || json(r#"{"success":false}"#));
    for kind in [ErrorKind::Auth, ErrorKind::Provider, ErrorKind::Provider] {
        assert_eq!(fake.account.credits(&session()).unwrap_err().kind, kind);
    }
}

#[test]
fn signing_out_ends_the_session_then_removes_it() {
    let store = saved();
    let fake = Fake::new();
    fake.account.sign_out(&store).unwrap();
    assert_eq!(fake.asked(LOGOUT), 1);
    assert_eq!(fake.server.recorded()[0].header("session"), Some(SESSION));
    assert!(Session::load(&store).unwrap().is_none());
    fake.account.sign_out(&store).unwrap();
    assert_eq!(fake.asked(LOGOUT), 1);
}

#[test]
fn an_unconfirmed_sign_out_keeps_the_session_until_the_person_decides() {
    for answer in [cut_off, || status(500)] {
        let store = saved();
        let fake = Fake::new().then(LOGOUT, answer);
        assert!(!fake.account.sign_out(&store).unwrap_err().ended);
        assert!(Session::load(&store).unwrap().is_some());

        let before = fake.server.count();
        ArtCraftAccount::forget(&session(), &store).unwrap();
        assert!(Session::load(&store).unwrap().is_none());
        assert_eq!(fake.server.count(), before);
    }
}

#[test]
fn removing_a_session_from_this_computer_keeps_one_another_app_saved() {
    let store = saved();
    let shown = Session::load(&store).unwrap().unwrap();
    store.save_from_another_app("needle-newer");
    ArtCraftAccount::forget(&shown, &store).unwrap();
    ArtCraftAccount::forget_unreadable(&why(ErrorKind::Damaged), &store).unwrap();
    assert_eq!(store.held().as_deref(), Some("needle-newer"));
}

fn why(kind: ErrorKind) -> Error {
    Error::new(kind, "from an earlier read")
}

#[test]
fn a_sign_in_that_can_never_be_read_can_be_removed() {
    let store = saved().reads(&[true]);
    ArtCraftAccount::forget_unreadable(&why(ErrorKind::Storage), &store).unwrap();
    assert_eq!(store.held(), None);
}

#[test]
fn a_sign_in_that_fails_in_another_way_by_now_stays() {
    let store = saved().reads(&[true]);
    let changed = ArtCraftAccount::forget_unreadable(&why(ErrorKind::Damaged), &store).unwrap_err();
    assert_eq!(changed.kind, ErrorKind::Storage);
    assert_eq!(store.held().as_deref(), Some(SESSION));
}

#[test]
fn a_refusal_from_the_network_says_nothing_about_the_session() {
    let page = || Reply::Json(401, "<html>Sign in to this network</html>".to_owned());
    let answers: [fn() -> Reply; 3] = [page, || Reply::Json(401, "{}".to_owned()), || status(403)];
    for answer in answers {
        let fake = Fake::new().then(CREDITS, answer).then(CHECK, answer).then(LOGOUT, answer).then(CHECK, answer);
        assert_eq!(fake.account.credits(&session()).unwrap_err().kind, ErrorKind::Provider);
        assert_eq!(fake.account.check_session(&session()).unwrap_err().kind, ErrorKind::Provider);
        let store = saved();
        assert!(!fake.account.sign_out(&store).unwrap_err().ended);
        assert_eq!(store.held().as_deref(), Some(SESSION));
    }
}

#[test]
fn a_session_the_server_no_longer_accepts_can_still_be_signed_out() {
    let answers: [fn() -> Reply; 2] = [|| status(401), || json(r#"{"success":true,"logged_in":false,"user":null}"#)];
    for answer in answers {
        let store = saved();
        let fake = Fake::new().then(LOGOUT, || status(500)).then(CHECK, answer);
        fake.account.sign_out(&store).unwrap();
        assert!(Session::load(&store).unwrap().is_none());
    }
}

#[test]
fn signing_out_keeps_a_session_another_app_saved_meanwhile() {
    let store = Arc::new(saved());
    let other_app = Arc::clone(&store);
    let fake = Fake::new().then(LOGOUT, move || {
        other_app.save_from_another_app("needle-newer");
        json(r#"{"success":true}"#)
    });
    fake.account.sign_out(&*store).unwrap();
    assert_eq!(store.held().as_deref(), Some("needle-newer"));
}

#[test]
fn signing_out_removes_nothing_when_the_store_cannot_say_whose_session_it_holds() {
    let fake = Fake::new();
    let store = saved().reads(&[false, true]);
    let failed = fake.account.sign_out(&store).unwrap_err();
    assert!(failed.ended);
    assert_eq!(failed.error.kind, ErrorKind::Storage);
    assert!(!failed.error.message.contains("needle"));
    assert_eq!(store.held().as_deref(), Some(SESSION));
    assert_eq!(fake.ended(), [SESSION]);
}

#[test]
fn a_sign_out_that_only_failed_on_this_computer_says_so() {
    let refuses = saved().writes(&[true]);
    let mut ignores = saved();
    // A place it may only read still gives the session back.
    ignores.shadow = Some(SESSION);
    for store in [refuses, ignores] {
        let fake = Fake::new();
        let failed = fake.account.sign_out(&store).unwrap_err();
        assert!(failed.ended);
        assert!(!failed.error.message.contains(SESSION));
        assert_eq!(fake.asked(LOGOUT), 1);
    }
}

#[test]
fn a_store_that_cannot_be_locked_is_not_changed() {
    for (lock, kind) in [(Lock::Refuses, ErrorKind::Storage), (Lock::Skips, ErrorKind::Internal)] {
        let fake = Fake::new();
        let mut store = saved();
        store.lock = lock;
        let failed = fake.account.sign_out(&store).unwrap_err();
        assert!(failed.ended);
        let forgotten = ArtCraftAccount::forget(&session(), &store).unwrap_err();
        let damaged = ArtCraftAccount::forget_unreadable(&why(ErrorKind::Damaged), &store).unwrap_err();
        for error in [failed.error, forgotten, damaged] {
            assert_eq!(error.kind, kind);
            assert!(!error.message.contains("needle"));
        }
        assert_eq!(store.held().as_deref(), Some(SESSION));
    }
}

#[test]
fn an_error_never_repeats_a_session_the_store_named() {
    let read = Session::load(&saved().reads(&[true])).unwrap_err();
    let forgotten = ArtCraftAccount::forget(&session(), &saved().writes(&[true])).unwrap_err();
    let broken = TestStore::holding(Some("needle broken"));
    let damaged = ArtCraftAccount::forget_unreadable(&why(ErrorKind::Damaged), &broken.writes(&[true])).unwrap_err();
    let locked = ArtCraftAccount::forget_unreadable(&why(ErrorKind::Storage), &saved().reads(&[true]).writes(&[true])).unwrap_err();
    let fake = Fake::new();
    let kept = fake.account.sign_out(&saved().reads(&[true])).unwrap_err();
    assert!(!kept.ended);
    assert_eq!(fake.server.count(), 0);
    for error in [read, forgotten, damaged, locked, kept.error] {
        assert_eq!(error.kind, ErrorKind::Storage);
        assert!(!error.message.contains("needle"));
        assert_eq!(error.to_string(), error.message);
    }
}

#[test]
fn a_session_goes_to_the_service_and_nowhere_else() {
    for base in [
        "https://api.storyteller.ai.evil.example",
        "http://api.storyteller.ai",
        "https://api.storyteller.ai/other",
        "https://user@api.storyteller.ai",
        "http://127.0.0.1:1/path",
        "http://192.0.2.1:80",
        "",
    ] {
        assert!(ArtCraftAccount::new(AccountConfig::new(base)).is_err(), "{base}");
    }
    let elsewhere = Server::start(|_| status(200));
    let target = elsewhere.url.clone();
    let fake = Fake::new().then(CHECK, move || Reply::JsonWith(307, vec![("Location", target)], "{}".into()));
    assert!(fake.account.check_session(&session()).is_err());
    assert_eq!(elsewhere.count(), 0);
}

#[test]
fn the_service_and_the_website_are_the_real_ones() {
    let config = AccountConfig::default();
    assert_eq!(config.base, "https://api.storyteller.ai");
    assert!(ArtCraftAccount::new(config).is_ok());
    for (page, address) in [
        (WebPage::BuyCredits, "https://app.getartcraft.com/pricing#credits"),
        (WebPage::AboutCredits, "https://app.getartcraft.com/pricing"),
        (WebPage::Account, "https://app.getartcraft.com/"),
        (WebPage::CreateAccount, "https://app.getartcraft.com/signup"),
        (WebPage::Library, "https://app.getartcraft.com/library"),
        (WebPage::Help, "https://getartcraft.com/support"),
    ] {
        assert_eq!(page.address(), address);
    }
}

#[test]
fn an_answer_that_never_finishes_is_given_up() {
    let hurried = |config: &mut AccountConfig| config.request_timeout = Duration::from_millis(500);
    let fake = Fake::with(hurried).then(CHECK, || Reply::Held(r#"{"success":true,"#.into()));
    let error = fake.account.check_session(&session()).unwrap_err();
    assert_eq!(error.kind, ErrorKind::Network);
}

/// A readable answer of this many bytes.
fn answer_of(length: usize) -> String {
    let answer = r#"{"success":true,"logged_in":false}"#;
    format!("{answer}{}", " ".repeat(length - answer.len()))
}

#[test]
fn an_answer_that_is_too_large_is_refused_before_it_ends() {
    // Reading on would run into the time limit, which is another error.
    let fake = Fake::new().then(CHECK, || Reply::Held(answer_of(300 * 1024)));
    let error = fake.account.check_session(&session()).unwrap_err();
    assert_eq!(error.kind, ErrorKind::Provider);

    let fake = Fake::new().then(CHECK, || json(&answer_of(64 * 1024))).then(CHECK, || json(&answer_of(64 * 1024 + 1)));
    assert_eq!(fake.account.check_session(&session()), Ok(SessionCheck::SignedOut));
    assert!(fake.account.check_session(&session()).is_err());
}

#[test]
fn a_saved_value_that_cannot_be_a_session_is_not_sent_and_can_be_removed() {
    let too_long = "needle".repeat(1000);
    for value in ["needle\r\nx-other: 1", "", too_long.as_str()] {
        let store = TestStore::holding(Some(value));
        let error = Session::load(&store).unwrap_err();
        assert_eq!(error.kind, ErrorKind::Damaged);
        assert!(!error.message.contains("needle"));
        ArtCraftAccount::forget_unreadable(&error, &store).unwrap();
        assert!(Session::load(&store).unwrap().is_none());
    }
}
