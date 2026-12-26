use crate::fake::{
    APPROVAL, CHECK, DEVICE, Fake, SESSION, TestClock, approved, busy, created, created_at, created_body, cut_off, json, link, pending, signed_in,
    state, status,
};
use crate::server::{Reply, Server};
use crate::stores::TestStore;
use craft_artcraft_account::{AccountConfig, ArtCraftAccount, CancelToken, Clock, EndReason, ErrorKind, Session, WaitState};
use std::sync::{Arc, Mutex};
use std::time::Duration;

fn failed_kind(reason: &EndReason) -> Option<ErrorKind> {
    match reason {
        EndReason::Failed(error) => Some(error.kind),
        _ => None,
    }
}

#[test]
fn an_approved_sign_in_is_saved_only_after_the_person_confirms() {
    let fake = Fake::new().poll(pending).poll(|| state("approved", ""));
    let request = fake.account.start_sign_in().unwrap();
    assert_eq!(request.link().expose(), link(APPROVAL));
    assert_eq!(request.code(), "BCDF-GHJK");

    let store = TestStore::default();
    let found = request.wait(&CancelToken::new(), &mut |_| {}).unwrap();
    assert_eq!(found.account().username, "mira");
    assert!(Session::load(&store).unwrap().is_none());

    found.confirm(&store).unwrap();
    assert!(Session::load(&store).unwrap().is_some());
    assert!(fake.session_open());
    assert_eq!((fake.started(), fake.polled()), (1, 3));
    for request in fake.server.recorded() {
        for header in ["cookie", "authorization", "origin"] {
            assert!(request.header(header).is_none(), "{header}");
        }
        assert!(!request.path.contains("needle"));
    }
}

#[test]
fn a_request_that_ends_on_the_server_ends_the_wait() {
    let ends = [(state("failed", "user_declined"), EndReason::Declined), (state("failed", "expired"), EndReason::Expired)];
    for (reply, expected) in ends {
        let fake = Fake::new().poll(|| reply);
        let ended = fake.sign_in().unwrap_err();
        assert_eq!(ended.reason, expected);
        assert!(ended.still_open.is_none());
        assert_eq!(fake.polled(), 1);
    }
}

#[test]
fn a_state_this_version_does_not_know_stops_the_sign_in() {
    let unknown = [state("paused", ""), state("failed", "moved"), json(r#"{"success":true}"#)];
    for reply in unknown {
        let fake = Fake::new().poll(|| reply);
        let ended = fake.sign_in().unwrap_err();
        assert_eq!(failed_kind(&ended.reason), Some(ErrorKind::Provider));
        assert!(!ended.maybe_open);
        assert_eq!(fake.polled(), 1);
    }
}

#[test]
fn a_session_that_was_given_out_and_never_arrived_is_reported() {
    let unusable = json(r#"{"success":true,"status":"redeemed","maybe_signed_session":"needle broken"}"#);
    for reply in [state("redeemed", ""), unusable] {
        let fake = Fake::new().poll(|| reply);
        let ended = fake.sign_in().unwrap_err();
        assert_eq!(failed_kind(&ended.reason), Some(ErrorKind::Provider));
        assert!(ended.maybe_open);
    }

    // The last answer before the end is lost, or the server only limits the questions.
    for (last, maybe_open) in [(500, true), (429, false)] {
        let fake = Fake::new().create(|| created_at("Wed, 23 Dec 2026 10:19:53 GMT", &link(APPROVAL))).poll(move || status(last));
        let ended = fake.sign_in().unwrap_err();
        assert_eq!(ended.reason, EndReason::Expired);
        assert_eq!(ended.maybe_open, maybe_open);
    }
}

#[test]
fn a_session_that_arrives_at_the_end_is_still_looked_up() {
    let fake =
        Fake::new().create(|| created_at("Wed, 23 Dec 2026 10:19:53 GMT", &link(APPROVAL))).then(CHECK, || status(500)).then(CHECK, || status(500));
    assert_eq!(fake.sign_in().unwrap().account().username, "mira");
}

#[test]
fn a_look_up_that_keeps_failing_ends_the_session() {
    let mut fake = Fake::new();
    for _ in 0..20 {
        fake = fake.then(CHECK, || status(500));
    }
    let ended = fake.sign_in().unwrap_err();
    assert_eq!(failed_kind(&ended.reason), Some(ErrorKind::Provider));
    assert!(!fake.session_open());
}

#[test]
fn a_new_session_the_server_does_not_accept_is_an_error() {
    let fake = Fake::new().then(CHECK, || status(401));
    let ended = fake.sign_in().unwrap_err();
    assert_eq!(failed_kind(&ended.reason), Some(ErrorKind::Auth));
    assert!(!fake.session_open());
}

#[test]
fn a_session_under_an_unknown_state_is_ended() {
    let body = format!(r#"{{"success":true,"status":"paused","maybe_signed_session":"{SESSION}"}}"#);
    let fake = Fake::new().poll(move || json(&body));
    let ended = fake.sign_in().unwrap_err();
    assert_eq!(failed_kind(&ended.reason), Some(ErrorKind::Provider));
    assert!(!fake.session_open());
}

#[test]
fn a_lost_answer_is_asked_again_for_the_same_request() {
    let fake = Fake::new().poll(cut_off).poll(|| status(500)).poll(|| status(429)).poll(pending).poll(approved).then(CHECK, cut_off);
    let mut shown = Vec::new();
    let found = fake.sign_in_with(&CancelToken::new(), &mut |state| shown.push(state));
    assert_eq!(found.unwrap().account().username, "mira");
    assert_eq!(fake.started(), 1);
    let once = [WaitState::Interrupted, WaitState::Waiting];
    assert_eq!(shown, [once, once].concat());
    // The pauses grew: five questions at the usual pace would take less.
    assert!(fake.clock.now() > Duration::from_secs(5 * 6));
    for request in fake.server.recorded() {
        if request.path.ends_with("/poll") {
            assert_eq!(request.body_json()["device_token"], DEVICE);
        }
    }
}

#[test]
fn an_answer_that_will_not_change_is_not_asked_again() {
    let fake = Fake::new().poll(|| status(401));
    let ended = fake.sign_in().unwrap_err();
    assert_eq!(failed_kind(&ended.reason), Some(ErrorKind::Auth));
    assert_eq!(fake.polled(), 1);
}

#[test]
fn starting_sends_one_request_whatever_comes_back() {
    let answers: [(fn() -> Reply, ErrorKind); 5] = [
        (|| status(429), ErrorKind::RateLimited),
        (|| status(400), ErrorKind::InvalidRequest),
        (|| status(500), ErrorKind::Provider),
        (cut_off, ErrorKind::Network),
        (|| json("not json"), ErrorKind::Provider),
    ];
    for (answer, kind) in answers {
        let fake = Fake::new().create(answer);
        assert_eq!(fake.account.start_sign_in().unwrap_err().kind, kind);
        assert_eq!(fake.server.count(), 1);
    }
    let closed = Server::closed();
    let offline = ArtCraftAccount::new(AccountConfig::new(closed.url.as_str())).unwrap();
    assert_eq!(offline.start_sign_in().unwrap_err().kind, ErrorKind::Network);
}

#[test]
fn only_the_approval_page_with_one_token_is_accepted() {
    let good = link(APPROVAL);
    let wrong = [
        good.replace("app.getartcraft.com", "app.getartcraft.com.evil.example"),
        good.replace("app.getartcraft.com", "me@evil.example"),
        good.replace("https", "http"),
        good.replace("/login/desktop", "/login"),
        good.replace('#', "?"),
        format!("{good}&next=x"),
        link("short"),
        link(&APPROVAL.replace('-', "%")),
        String::new(),
    ];
    for bad in wrong {
        let answer = bad.clone();
        let fake = Fake::new().create(move || created(&answer));
        let error = fake.account.start_sign_in().unwrap_err();
        assert_eq!(error.kind, ErrorKind::Provider, "{bad}");
        assert!(!error.message.contains("needle"));
    }
}

#[test]
fn the_wait_ends_with_the_request_even_when_the_server_never_says_so() {
    // One minute is left by the server's clock, which this computer's clock does not match.
    let mut fake = Fake::new().create(|| created_at("Wed, 23 Dec 2026 10:19:00 GMT", &link(APPROVAL)));
    for _ in 0..50 {
        fake = fake.poll(pending);
    }
    let request = fake.account.start_sign_in().unwrap();
    assert_eq!(request.time_left(), Duration::from_secs(60));
    let ended = request.wait(&CancelToken::new(), &mut |_| {}).unwrap_err();
    assert_eq!(ended.reason, EndReason::Expired);
    assert!((1..=12).contains(&fake.polled()));
}

#[test]
fn an_end_time_that_makes_no_sense_does_not_expire_the_request() {
    for ends in ["2020-01-01T00:00:00Z", "2099-01-01T00:00:00Z", "soon"] {
        let body = created_body(&link(APPROVAL)).replace("2026-12-23T10:20:00Z", ends);
        let date = "Wed, 23 Dec 2026 10:00:00 GMT".to_owned();
        let fake = Fake::new().create(move || Reply::JsonWith(200, vec![("Date", date)], body));
        let left = fake.account.start_sign_in().unwrap().time_left();
        assert_eq!(left, Duration::from_secs(20 * 60), "{ends}");
    }
    // Without the server's own time, this computer's is used.
    let body = created_body(&link(APPROVAL)).replace("2026-12-23T10:20:00Z", "2020-01-01T00:00:00Z");
    let fake = Fake::new().create(move || json(&body));
    assert_eq!(fake.account.start_sign_in().unwrap().time_left(), Duration::from_secs(20 * 60));
}

#[test]
fn an_answer_that_takes_long_does_not_lengthen_the_request() {
    let fake = Fake::new();
    let clock = Arc::clone(&fake.clock);
    let fake = fake.create(move || {
        clock.pause(Duration::from_secs(6), None);
        created_at("Wed, 23 Dec 2026 10:19:40 GMT", &link(APPROVAL))
    });
    assert_eq!(fake.account.start_sign_in().unwrap().time_left(), Duration::from_secs(20 - 6));
}

#[test]
fn a_name_that_could_pass_for_another_is_refused_and_its_session_ended() {
    for name in ["mira\u{202e}xyz", "mi\u{ad}ra", "mira ", "mir\u{430}", ""] {
        let fake = Fake::new().then(CHECK, || signed_in(name));
        let ended = fake.sign_in().unwrap_err();
        assert_eq!(failed_kind(&ended.reason), Some(ErrorKind::Provider));
        assert_eq!(fake.asked(CHECK), 1);
        assert!(!fake.session_open());
    }
}

#[test]
fn an_approval_in_the_last_seconds_is_still_collected() {
    let mut fake = Fake::new().create(|| created_at("Wed, 23 Dec 2026 10:19:42 GMT", &link(APPROVAL)));
    // After 5 and 15 seconds of the 18 the next pause would pass the end.
    fake = fake.poll(|| status(500)).poll(|| status(500));
    assert_eq!(fake.sign_in().unwrap().account().username, "mira");
    assert_eq!(fake.clock.now(), Duration::from_secs(16));
}

#[test]
fn a_wait_that_starts_in_the_last_two_seconds_asks_once() {
    let late = |fake: Fake| {
        let fake = fake.create(|| created_at("Wed, 23 Dec 2026 10:19:42 GMT", &link(APPROVAL)));
        let request = fake.account.start_sign_in().unwrap();
        fake.clock.pause(Duration::from_secs(17), None);
        let ended = request.wait(&CancelToken::new(), &mut |_| {}).map(|found| found.account().username.clone());
        (fake, ended)
    };
    assert_eq!(late(Fake::new()).1.unwrap(), "mira");
    let (fake, ended) = late(Fake::new().poll(pending).poll(pending));
    assert_eq!((ended.unwrap_err().reason, fake.polled()), (EndReason::Expired, 1));
}

/// Time that also moves by `step` once, right after the next look at it.
#[derive(Default)]
struct PassingClock {
    time: TestClock,
    step: Mutex<Duration>,
}

impl Clock for PassingClock {
    fn now(&self) -> Duration {
        let now = self.time.now();
        self.time.pause(std::mem::take(&mut *self.step.lock().unwrap()), None);
        now
    }

    fn pause(&self, time: Duration, cancel: Option<&CancelToken>) {
        self.time.pause(time, cancel);
    }
}

#[test]
fn a_wait_that_starts_just_before_the_last_two_seconds_still_asks() {
    let clock = Arc::new(PassingClock::default());
    let fake = Fake::with(|config| config.clock = clock.clone());
    let fake = fake.create(|| created_at("Wed, 23 Dec 2026 10:19:42 GMT", &link(APPROVAL)));
    let request = fake.account.start_sign_in().unwrap();
    // The request lasts 18 seconds. The last two begin right after the wait first looks at the time.
    clock.pause(Duration::from_millis(15_999), None);
    *clock.step.lock().unwrap() = Duration::from_millis(1);
    let found = request.wait(&CancelToken::new(), &mut |_| {}).unwrap();
    assert_eq!((found.account().username.as_str(), fake.polled()), ("mira", 1));
}

#[test]
fn a_pause_the_server_asks_for_is_kept_up_to_two_minutes() {
    for (asked, kept) in [("40", 40), ("120", 120), ("3600", 120)] {
        let fake = Fake::new().poll(move || busy(asked));
        fake.sign_in().unwrap().reject().unwrap();
        assert_eq!(fake.clock.now(), Duration::from_secs(5 + kept), "{asked}");
    }
}

#[test]
fn a_very_long_interval_does_not_skip_the_approval() {
    let body = created_body(&link(APPROVAL)).replace(":5}", ":86400}");
    assert!(body.contains("86400"));
    let date = "Wed, 23 Dec 2026 10:00:00 GMT".to_owned();
    let fake = Fake::new().create(move || Reply::JsonWith(200, vec![("Date", date)], body));
    fake.sign_in().unwrap().reject().unwrap();
    assert_eq!(fake.clock.now(), Duration::from_secs(120));
}

#[test]
fn a_device_token_or_code_of_another_form_is_refused() {
    let wrong = [
        (DEVICE, "needle-short".to_owned()),
        (DEVICE, DEVICE.replace('-', "%")),
        ("BCDFGHJK", "BCDFGHJ".to_owned()),
        ("BCDFGHJK", "BCDFGHJKL".to_owned()),
        ("BCDFGHJK", "bcdfghjk".to_owned()),
        ("BCDFGHJK", "BCDFGHJ0".to_owned()),
        // Eight bytes, with a letter across the middle.
        ("BCDFGHJK", "BCD\u{e9}GHJ".to_owned()),
    ];
    for (good, bad) in wrong {
        let body = created_body(&link(APPROVAL)).replace(good, &bad);
        let fake = Fake::new().create(move || json(&body));
        let error = fake.account.start_sign_in().unwrap_err();
        assert_eq!(error.kind, ErrorKind::Provider, "{bad}");
        assert!(!error.message.contains("needle"));
    }
}
