//! From the answer to the finished picture, also after a restart.
use super::*;
use crate::fake::{busy, cut_off, status};
use craft_artcraft_account::generate::{Failure, Privacy, SaveProblem};
use craft_artcraft_account::{Clock, ErrorKind};
use std::fs::File;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

const DAY: i64 = 24 * 60 * 60;

fn seconds(seconds: u64) -> Option<Duration> {
    Some(Duration::from_secs(seconds))
}

impl Studio {
    /// The kind of the error of one step.
    fn fails(&self, id: &JobId) -> ErrorKind {
        self.advance(id).unwrap_err().kind
    }

    fn started_on_disk(&self) -> JobId {
        self.write(json!({ "stage": "started", "job": "needle_job" }))
    }
}

#[test]
fn a_picture_is_marked_private_downloaded_and_saved() {
    let studio = Studio::new();
    let id = studio.started().id;
    studio.server.count();
    let done = studio.advance(&id).unwrap();
    let JobState::Ready { file } = &done.job.state else { panic!("{:?}", done.job) };
    assert_eq!(std::fs::read(file).unwrap(), png(4, 4));
    assert_eq!((done.job.private, done.next), (Privacy::Private, None));

    let marked = studio.requests_to(PRIVATE);
    assert_eq!(marked.iter().map(Recorded::body_json).collect::<Vec<_>>(), [json!({ "creator_set_visibility": "private" })]);
    assert_eq!(marked[0].header("session"), Some(SESSION));
    assert_eq!(studio.requests_to(FILE)[0].header("session"), None);
    let order: Vec<String> = studio.server.recorded().into_iter().map(|request| request.path).collect();
    let place = |path: &str| order.iter().position(|asked| asked == path).unwrap();
    assert!(place(GENERATE) < place(PRIVATE) && place(PRIVATE) < place(FILE), "{order:?}");

    let before = studio.server.count();
    assert_eq!(studio.advance(&id).unwrap(), done);
    assert_eq!(studio.generator.make_private(&id, &CancelToken::new()).unwrap(), done.job);
    assert_eq!(studio.server.count(), before, "a finished job asks nothing");
    assert!(studio.generator.unfinished().unwrap().is_empty());
}

#[test]
fn every_status_has_one_meaning() {
    let failed = |category: &'static str| json!({ "status": "complete_failure", "maybe_failure_category": category });
    let cases = [
        (json!({ "status": "pending" }), JobState::Making { percent: None }),
        (json!({ "status": "started", "progress_percentage": 40 }), JobState::Making { percent: Some(40) }),
        (json!({ "status": "started", "progress_percentage": 140 }), JobState::Making { percent: Some(100) }),
        (json!({ "status": "attempt_failed" }), JobState::Making { percent: None }),
        (json!({ "status": "a_new_one" }), JobState::Making { percent: None }),
        (json!({ "status": "complete_failure" }), JobState::Failed(Failure::Other)),
        (json!({ "status": "dead" }), JobState::Failed(Failure::Other)),
        (json!({ "status": "cancelled_by_user" }), JobState::Failed(Failure::Other)),
        (json!({ "status": "cancelled_by_system" }), JobState::Failed(Failure::Other)),
        (failed("model_rules_violation"), JobState::Failed(Failure::Rules)),
        (failed("rule_bans_user_text_prompt"), JobState::Failed(Failure::Rules)),
        (failed("generation_failed"), JobState::Failed(Failure::Other)),
    ];
    for (body, expected) in cases {
        let studio = Studio::new();
        let id = studio.started().id;
        let answer = body.clone();
        studio.always(JOB, move || job(answer.clone(), Value::Null));
        let advanced = studio.advance(&id).unwrap();
        assert_eq!(advanced.job.state, expected, "{body}");
        let goes_on = matches!(expected, JobState::Making { .. });
        assert_eq!(advanced.next.is_some(), goes_on, "{body}");
        let next = studio.press();
        assert_eq!(next.is_err_and(|refused| refused == NotSent::Busy), goes_on, "{body}: the next picture");
    }
}

#[test]
fn an_answer_without_a_status_changes_nothing() {
    let studio = Studio::new();
    let id = studio.started().id;
    studio.always(JOB, || json(r#"{"success":true}"#));
    assert_eq!(studio.fails(&id), ErrorKind::Provider);
    assert_eq!(studio.state(&id), JobState::Making { percent: None });
}

#[test]
fn the_questions_get_rarer_with_the_age_of_the_job() {
    let studio = Studio::new();
    studio.always(JOB, || making(1));
    let id = studio.started().id;
    for (wait, expected) in [(0, 2), (59, 2), (1, 5), (539, 5), (1, 60)] {
        studio.clock.pause(Duration::from_secs(wait), None);
        assert_eq!(studio.advance(&id).unwrap().next, seconds(expected), "after {wait} more seconds");
    }
    // The date was set back. The age still counts from the first question.
    studio.clock.move_date(-DAY);
    assert_eq!(studio.advance(&id).unwrap().next, seconds(60));
}

#[test]
fn an_error_changes_nothing_and_the_pause_after_it_grows() {
    let studio = Studio::new();
    let id = studio.started().id;
    let saved = studio.read(&id);
    studio.always(JOB, || status(500));
    for expected in [2, 4, 8, 16, 32, 60, 60] {
        let error = studio.advance(&id).unwrap_err();
        assert_eq!((error.kind, studio.generator.pause_after(&id, &error)), (ErrorKind::Provider, seconds(expected)));
    }
    assert_eq!(studio.read(&id), saved);
    studio.always(JOB, || making(1));
    studio.advance(&id).unwrap();
    studio.always(JOB, || busy("90"));
    let error = studio.advance(&id).unwrap_err();
    assert_eq!(studio.generator.pause_after(&id, &error), seconds(90), "ArtCraft asked for it");
    studio.always(JOB, || busy("18446744073709551615"));
    let error = studio.advance(&id).unwrap_err();
    assert_eq!(studio.generator.pause_after(&id, &error), seconds(3600), "no answer stops the work for longer");
    assert_eq!(studio.generator.pause_after(&id, &Error::new(ErrorKind::Auth, "")), None);
}

#[test]
fn following_goes_on_after_errors_until_the_picture_is_there() {
    let studio = Studio::new();
    let id = studio.started().id;
    let asked = AtomicUsize::new(0);
    studio.answer(move |request| match (request.path.as_str(), asked.load(Ordering::SeqCst)) {
        (JOB, turn) => {
            asked.fetch_add(1, Ordering::SeqCst);
            match turn {
                0 => Some(making(10)),
                1 => Some(cut_off()),
                2 => Some(status(502)),
                3 => Some(making(80)),
                _ => None,
            }
        }
        _ => None,
    });
    let mut seen = Vec::new();
    let done = studio.generator.follow(&id, &CancelToken::new(), &mut |job| seen.push(job.state.clone())).unwrap();
    let [JobState::Making { percent: Some(10) }, JobState::Making { percent: Some(80) }, last] = seen.as_slice() else { panic!("{seen:?}") };
    assert_eq!(last, &done.state);
    assert!(matches!(last, JobState::Ready { .. }));
    assert_eq!(studio.paid(), 1);
}

#[test]
fn a_cancel_ends_following_and_loses_nothing() {
    let studio = Studio::new();
    let id = studio.started().id;
    studio.always(JOB, || making(10));
    let cancel = CancelToken::new();
    let stopped = studio.generator.follow(&id, &cancel, &mut |_| cancel.cancel()).unwrap_err();
    assert_eq!(stopped.kind, ErrorKind::Cancelled);
    assert_eq!(studio.restarted().unfinished().unwrap(), [id]);
}

#[test]
fn an_ended_sign_in_and_another_account_leave_the_job_as_it_is() {
    let studio = Studio::new();
    let id = studio.started().id;
    let asked = studio.asked(JOB);
    studio.clock.pause(Duration::from_secs(61), None);
    studio.always(CHECK, || json(r#"{"success":true,"logged_in":false}"#));
    assert_eq!(studio.fails(&id), ErrorKind::Auth);
    studio.always(CHECK, || json(r#"{"success":true,"logged_in":true,"user":{"user_token":"user_2","username":"noor"}}"#));
    assert_eq!(studio.fails(&id), ErrorKind::OtherAccount);
    assert_eq!(studio.asked(JOB), asked);
    studio.answer(|_| None);
    assert!(matches!(studio.follow(&id).state, JobState::Ready { .. }));
}

#[test]
fn every_stage_goes_on_after_a_restart_without_a_paid_request() {
    let picture = std::env::temp_dir().join("there-is-no-such-picture.png");
    let picture = picture.to_str().unwrap();
    let job = json!({ "job": "needle_job", "media": "needle_media", "file": picture });
    let cases = [
        // The stage, whether it is private, what is asked for, and whether work is left at the start.
        ("sending", "not_yet", &[][..], false),
        ("started", "not_yet", &[JOB, PRIVATE, FILE][..], true),
        ("finished", "not_yet", &[PRIVATE, JOB, FILE][..], true),
        ("finished", "yes", &[JOB, FILE][..], true),
        ("saved", "not_yet", &[PRIVATE][..], true),
        ("saved", "failed", &[PRIVATE][..], true),
        ("saved", "yes", &[][..], false),
        ("refused", "not_yet", &[][..], false),
        ("failed", "not_yet", &[][..], false),
    ];
    for (stage, private, expected, work) in cases {
        let studio = Studio::new();
        let mut record = job.clone();
        record["stage"] = json!(stage);
        record["private"] = json!(private);
        let id = studio.write(record);
        assert_eq!(!studio.generator.unfinished().unwrap().is_empty(), work, "{stage}, {private}");
        assert_eq!(studio.advance(&id).unwrap().next, None, "{stage}, {private}");
        let asked: Vec<String> = studio.server.recorded().into_iter().map(|request| request.path).filter(|path| path != CHECK).collect();
        assert_eq!(asked, expected, "{stage}, {private}");
        assert_eq!(studio.paid(), 0);
        if work {
            assert!(studio.generator.unfinished().unwrap().is_empty(), "{stage}, {private}: done");
        }
    }
}

#[test]
fn a_job_of_a_closed_question_is_not_followed() {
    let studio = Studio::new();
    let id = studio.write(json!({ "stage": "new_try" }));
    assert_eq!(studio.records.job(&id).unwrap(), None);
    assert!(studio.records.jobs().unwrap().jobs.is_empty());
    assert_eq!(studio.advance(&id).unwrap().next, None);
    assert_eq!(studio.server.count(), 0);
}

#[test]
fn a_removed_picture_that_was_not_downloaded_is_found_without_a_session() {
    let studio = Studio::new();
    let id = studio.write(json!({ "stage": "finished", "job": "needle_job", "media": "needle_media", "private": "failed" }));
    studio.records.remove(&id).unwrap();
    let next_start = studio.records_of(&mira());
    assert!(next_start.jobs().unwrap().jobs.is_empty(), "no row shows it");
    assert_eq!(next_start.unfinished().unwrap(), std::slice::from_ref(&id));
    assert_eq!(studio.server.count(), 0);

    studio.follow(&id);
    assert_eq!(studio.pictures().len(), 1);
    assert!(next_start.unfinished().unwrap().is_empty(), "nothing is left to do");
}

#[test]
fn several_finished_pictures_are_all_found_after_a_restart() {
    let studio = Studio::new();
    let ids: Vec<JobId> = (1..=5)
        .map(|n| studio.write(json!({ "id": format!("{n:032}"), "stage": "started", "job": "needle_job", "waiting": false, "removed": n == 1 })))
        .collect();
    let generator = studio.restarted();
    let mut left = generator.unfinished().unwrap();
    left.sort();
    assert_eq!(left, ids, "a removed row still has work");
    for id in &left {
        generator.follow(id, &CancelToken::new(), &mut |_| {}).unwrap();
    }
    assert_eq!(studio.pictures().len(), 5);
    assert_eq!(studio.records.jobs().unwrap().jobs.len(), 4);
}

#[test]
fn a_job_that_is_not_found_is_given_up_after_a_day_of_asking() {
    let studio = Studio::new();
    let id = studio.started_on_disk();
    studio.always(JOB, || status(404));
    studio.clock.move_date(2 * DAY);
    assert_eq!(studio.advance(&id).unwrap().next, seconds(60), "one answer after two days says little");
    studio.clock.move_date(DAY - 1);
    studio.advance(&id).unwrap();
    assert!(studio.advance(&id).unwrap().next.is_some(), "not a whole day yet");
    studio.clock.move_date(1);
    let given_up = studio.advance(&id).unwrap();
    assert_eq!((given_up.job.state, given_up.next), (JobState::Failed(Failure::Other), None));

    let asked = studio.asked(JOB);
    studio.advance(&id).unwrap();
    assert_eq!(studio.asked(JOB), asked, "not asked again until the next start");
    let next_start = studio.restarted();
    assert_eq!(next_start.unfinished().unwrap(), std::slice::from_ref(&id));
    next_start.advance(&id, &CancelToken::new()).unwrap();
    next_start.advance(&id, &CancelToken::new()).unwrap();
    assert_eq!(studio.asked(JOB), asked + 1);

    studio.answer(|_| None);
    let found = studio.restarted().follow(&id, &CancelToken::new(), &mut |_| {}).unwrap();
    assert!(matches!(found.state, JobState::Ready { .. }));
}

#[test]
fn another_answer_between_starts_the_day_anew() {
    let studio = Studio::new();
    let id = studio.started_on_disk();
    studio.always(JOB, || status(404));
    for _ in 0..3 {
        studio.advance(&id).unwrap();
    }
    studio.always(JOB, || status(500));
    studio.fails(&id);
    studio.clock.move_date(DAY);
    studio.always(JOB, || status(404));
    assert!(studio.advance(&id).unwrap().next.is_some());
    // No answer at all says nothing.
    let since = studio.read(&id)["missing_since"].clone();
    studio.always(JOB, || Reply::Raw(Vec::new()));
    studio.fails(&id);
    assert_eq!(studio.read(&id)["missing_since"], since);
}

#[test]
fn a_finished_job_without_a_picture_is_asked_a_few_times() {
    let studio = Studio::new();
    let id = studio.started().id;
    studio.always(JOB, || job(json!({ "status": "complete_success" }), Value::Null));
    for _ in 0..4 {
        let advanced = studio.advance(&id).unwrap();
        assert_eq!((advanced.job.state, advanced.next), (JobState::Making { percent: None }, seconds(2)));
    }
    let given_up = studio.advance(&id).unwrap();
    assert_eq!((given_up.job.state, given_up.next), (JobState::Finished { why: Some(SaveProblem::Download) }, None));
    assert_eq!(studio.read(&id)["stage"], "started");
    let asked = studio.asked(JOB);
    studio.advance(&id).unwrap();
    assert_eq!(studio.asked(JOB), asked);

    studio.answer(|_| None);
    let saved = studio.generator.download_again(&id, None, &CancelToken::new()).unwrap();
    assert!(matches!(saved.state, JobState::Ready { .. }), "{saved:?}");
    assert_eq!((saved.private, studio.asked(JOB)), (Privacy::Private, asked + 1));
}

#[test]
fn the_last_answer_without_a_picture_counts_once_it_is_in_the_record() {
    fn empty() -> Reply {
        job(json!({ "status": "complete_success" }), Value::Null)
    }
    let studio = Studio::new();
    let id = studio.started().id;
    studio.always(JOB, empty);
    for _ in 0..4 {
        studio.advance(&id).unwrap();
    }
    let mend = studio.unreadable_during(&id, JOB, || Some(empty()));
    assert_eq!(studio.fails(&id), ErrorKind::Damaged);
    mend();
    studio.always(JOB, empty);
    assert_eq!(studio.advance(&id).unwrap().job.state, JobState::Finished { why: Some(SaveProblem::Download) });
}

#[test]
fn a_finished_job_without_a_picture_checks_whose_session_it_is() {
    let studio = Studio::new();
    let id = studio.started().id;
    studio.answer(|request| match request.path.as_str() {
        JOB => Some(job(json!({ "status": "complete_success" }), Value::Null)),
        CHECK => Some(json(r#"{"success":true,"logged_in":true,"user":{"user_token":"user_2","username":"noor"}}"#)),
        _ => None,
    });
    assert_eq!(studio.fails(&id), ErrorKind::OtherAccount);
    assert_eq!(studio.state(&id), JobState::Making { percent: None });
}

#[test]
fn two_windows_do_the_work_once() {
    let studio = Studio::new();
    let id = studio.started().id;
    let lock = File::create(studio.dir().join(format!("{}.lock", id.as_str()))).unwrap();
    lock.lock().unwrap();
    let before = studio.server.count();
    let other = studio.advance(&id).unwrap();
    assert_eq!((other.job.state, other.next), (JobState::Making { percent: None }, seconds(5)));
    assert_eq!(studio.server.count(), before);
    lock.unlock().unwrap();

    let second = studio.restarted();
    studio.advance(&id).unwrap();
    assert!(matches!(second.advance(&id, &CancelToken::new()).unwrap().job.state, JobState::Ready { .. }));
    assert_eq!((studio.asked(PRIVATE), studio.asked(FILE)), (1, 1));
}

#[test]
fn a_request_on_its_way_in_another_window_is_not_a_question() {
    let studio = Studio::new();
    let id = studio.write(json!({}));
    let lock = File::create(studio.dir().join(format!("{ID}.lock"))).unwrap();
    lock.lock().unwrap();
    let advanced = studio.advance(&id).unwrap();
    assert_eq!((advanced.job.state, advanced.next), (JobState::Sending, seconds(5)));
    lock.unlock().unwrap();
    assert_eq!(studio.state(&id), JobState::Unsure);
}

#[test]
fn there_is_nothing_to_follow_without_a_record() {
    let studio = Studio::new();
    assert_eq!(studio.fails(&JobId::parse(ID).unwrap()), ErrorKind::Gone);
    assert_eq!(studio.server.count(), 0);
}
