use crate::fake::{CHECK, Fake, LOGOUT, SESSION, approved, busy, cut_off, json, pending, signed_in, state, status};
use craft_artcraft_account::{CancelToken, Clock, EndReason, SystemClock, WaitState};
use std::time::Duration;

#[test]
fn a_cancel_before_the_first_question_asks_nothing() {
    let fake = Fake::new();
    let cancel = CancelToken::new();
    cancel.cancel();
    let ended = fake.sign_in_with(&cancel, &mut |_| {}).unwrap_err();
    assert_eq!(ended.reason, EndReason::Cancelled);
    assert_eq!(fake.polled(), 0);
}

#[test]
fn a_cancel_ends_a_pause_of_the_real_clock() {
    let cancel = CancelToken::new();
    let clock = SystemClock::default();
    std::thread::scope(|threads| {
        // Without the cancel this pause outlasts every test run.
        threads.spawn(|| clock.pause(Duration::from_secs(24 * 60 * 60), Some(&cancel)));
        cancel.clone().cancel();
    });
    assert!(cancel.is_cancelled());
}

#[test]
fn a_cancel_while_a_question_is_out_stops_the_questions() {
    let answers = [pending, || state("failed", "user_declined"), || state("failed", "expired"), || status(401)];
    for answer in answers {
        let cancel = CancelToken::new();
        let press = cancel.clone();
        let fake = Fake::new().poll(move || {
            press.cancel();
            answer()
        });
        let ended = fake.sign_in_with(&cancel, &mut |_| {}).unwrap_err();
        assert_eq!(ended.reason, EndReason::Cancelled);
        assert_eq!((fake.polled(), fake.asked(LOGOUT)), (1, 0));
    }
}

#[test]
fn an_approval_that_arrives_after_the_cancel_is_ended() {
    let cancel = CancelToken::new();
    let press = cancel.clone();
    let fake = Fake::new().poll(move || {
        press.cancel();
        approved()
    });
    let ended = fake.sign_in_with(&cancel, &mut |_| {}).unwrap_err();
    assert_eq!(ended.reason, EndReason::Cancelled);
    assert!(ended.still_open.is_none());
    assert!(!fake.session_open());
    // The canceled account is not looked up.
    assert_eq!(fake.asked(CHECK), 0);
}

#[test]
fn a_session_under_an_unknown_state_after_the_cancel_is_ended_as_cancelled() {
    let cancel = CancelToken::new();
    let press = cancel.clone();
    let body = format!(r#"{{"success":true,"status":"paused","maybe_signed_session":"{SESSION}"}}"#);
    let fake = Fake::new().poll(move || {
        press.cancel();
        json(&body)
    });
    let ended = fake.sign_in_with(&cancel, &mut |_| {}).unwrap_err();
    assert_eq!(ended.reason, EndReason::Cancelled);
    assert!(ended.still_open.is_none());
    assert_eq!((fake.polled(), fake.asked(LOGOUT)), (1, 1));
}

#[test]
fn a_session_in_an_answer_lost_before_the_cancel_is_collected_and_ended() {
    let cancel = CancelToken::new();
    let press = cancel.clone();
    let fake = Fake::new().poll(move || {
        press.cancel();
        cut_off()
    });
    let ended = fake.sign_in_with(&cancel, &mut |_| {}).unwrap_err();
    assert_eq!(ended.reason, EndReason::Cancelled);
    assert_eq!((fake.polled(), fake.asked(LOGOUT)), (2, 1));
    assert!(!ended.maybe_open);
    assert!(!fake.session_open());
}

#[test]
fn a_cancel_after_a_lost_answer_that_held_no_session_ends_nothing() {
    let cancel = CancelToken::new();
    let press = cancel.clone();
    let lost = move || {
        press.cancel();
        cut_off()
    };
    let fake = Fake::new().poll(lost).poll(pending);
    let ended = fake.sign_in_with(&cancel, &mut |_| {}).unwrap_err();
    assert_eq!(ended.reason, EndReason::Cancelled);
    assert!(!ended.maybe_open);
    assert_eq!((fake.polled(), fake.asked(LOGOUT)), (2, 0));
}

#[test]
fn a_cancel_that_cannot_collect_a_lost_answer_says_so() {
    let cancel = CancelToken::new();
    let press = cancel.clone();
    let mut fake = Fake::new().poll(move || {
        press.cancel();
        cut_off()
    });
    for _ in 0..3 {
        fake = fake.poll(cut_off);
    }
    let ended = fake.sign_in_with(&cancel, &mut |_| {}).unwrap_err();
    assert_eq!(ended.reason, EndReason::Cancelled);
    assert_eq!(fake.polled(), 4);
    assert!(ended.maybe_open);
}

#[test]
fn a_cancel_while_the_account_is_looked_up_ends_the_session() {
    let cancel = CancelToken::new();
    let press = cancel.clone();
    let fake = Fake::new().then(CHECK, move || {
        press.cancel();
        signed_in("mira")
    });
    let ended = fake.sign_in_with(&cancel, &mut |_| {}).unwrap_err();
    assert_eq!(ended.reason, EndReason::Cancelled);
    assert!(!fake.session_open());
}

#[test]
fn a_cancel_from_the_last_change_report_ends_the_session() {
    let fake = Fake::new().then(CHECK, || status(500));
    let cancel = CancelToken::new();
    // The account arrives with the question that ends the interruption.
    let mut press = |state| {
        if state == WaitState::Waiting {
            cancel.cancel();
        }
    };
    let ended = fake.sign_in_with(&cancel, &mut press).unwrap_err();
    assert_eq!(ended.reason, EndReason::Cancelled);
    assert!(ended.still_open.is_none());
    assert_eq!(fake.asked(CHECK), 2);
    assert!(!fake.session_open());
}

#[test]
fn a_session_that_cannot_be_ended_is_given_back_to_try_again() {
    let cancel = CancelToken::new();
    let press = cancel.clone();
    let fake = Fake::new().without_sign_out().poll(move || {
        press.cancel();
        approved()
    });
    let ended = fake.sign_in_with(&cancel, &mut |_| {}).unwrap_err();
    assert_eq!(ended.reason, EndReason::Cancelled);
    assert_eq!(fake.asked(LOGOUT), 3);
    assert!(fake.session_open());

    ended.still_open.unwrap().end().unwrap();
    assert!(!fake.session_open());
}

#[test]
fn ending_a_session_is_tried_more_than_once() {
    let fake = Fake::new().then(LOGOUT, || status(500)).then(LOGOUT, || status(500));
    let found = fake.sign_in().unwrap();
    let before = fake.clock.now();
    found.reject().unwrap();
    assert!(!fake.session_open());
    // The second pause is twice the first.
    assert_eq!(fake.clock.now() - before, Duration::from_secs(1 + 2));
}

#[test]
fn a_session_is_given_back_when_the_server_asks_for_a_long_pause() {
    for (asked, attempts) in [("30", 2), ("31", 1)] {
        let fake = Fake::new().then(LOGOUT, move || busy(asked));
        let ended = fake.sign_in().unwrap().reject();
        assert_eq!(fake.asked(LOGOUT), attempts);
        assert_eq!(ended.is_ok(), attempts == 2, "{asked}");
        if let Err(open) = ended {
            assert_eq!(open.error().retry_after_secs, Some(31));
        }
    }
}
