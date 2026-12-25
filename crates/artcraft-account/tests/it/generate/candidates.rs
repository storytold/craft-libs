//! Answering the question whether a picture was started.
use super::*;
use crate::fake::START;
use craft_artcraft_account::generate::Candidates;
use craft_artcraft_account::{ErrorKind, generate::Failure};

/// `after` is in seconds after the press, by ArtCraft's clock.
fn recent(token: &str, after: i64) -> Value {
    let at = jiff::Timestamp::from_second(START.cast_signed() + after).unwrap();
    json!({
        "job_token": token,
        "request": { "maybe_model_type": "nano_banana_3", "maybe_model_title": "Three" },
        "created_at": at.to_string(),
    })
}

fn recent_jobs(jobs: &[Value]) -> Reply {
    json(&json!({ "success": true, "jobs": jobs }).to_string())
}

fn look(studio: &Studio, id: &JobId) -> Result<Candidates, Error> {
    studio.generator.candidates(id, &CancelToken::new())
}

/// How many candidates there are for a question when ArtCraft lists `jobs`.
fn found(jobs: Vec<Value>) -> usize {
    let studio = Studio::new();
    let id = studio.write(json!({}));
    studio.always(RECENT, move || recent_jobs(&jobs));
    look(&studio, &id).unwrap().found.len()
}

#[test]
fn jobs_from_the_time_of_the_press_are_candidates() {
    for (after, expected) in [(-121, 0), (-120, 1), (0, 1), (600, 1), (601, 0)] {
        assert_eq!(found(vec![recent("a", after)]), expected, "{after} seconds after the press");
    }
    assert_eq!(found(vec![recent("a", 1), recent("b", 2)]), 2, "the person chooses");
    assert_eq!(found(Vec::new()), 0);
}

#[test]
fn other_models_and_unusable_entries_are_left_out() {
    let mut other = recent("a", 1);
    other["request"]["maybe_model_type"] = json!("another_model");
    let mut unnamed = recent("b", 1);
    unnamed["request"] = json!({});
    let mut undated = recent("c", 1);
    undated["created_at"] = json!("yesterday");
    let studio = Studio::new();
    let id = studio.write(json!({}));
    let jobs = vec![other, unnamed, undated, recent("d/../e", 1), Value::Null];
    studio.always(RECENT, move || recent_jobs(&jobs));
    let left = look(&studio, &id).unwrap();
    assert_eq!(left.found.len(), 1);
    assert_eq!((left.found[0].model_name.as_deref(), left.found[0].created_at), (None, START.cast_signed() + 1));
    assert_eq!((left.balance_was, left.balance_now), (512, Some(512)));
    assert!(!format!("{left:?}").contains("job:"), "{left:?}");
}

#[test]
fn the_window_follows_the_clock_of_artcraft() {
    // This computer is an hour late, and ArtCraft says what time it is.
    let studio = Studio::new();
    let id = studio.write(json!({}));
    studio.always(RECENT, || {
        let date = "Wed, 23 Dec 2026 11:00:00 GMT".to_owned();
        let jobs = json!({ "success": true, "jobs": [recent("a", 3601), recent("b", 1)] });
        Reply::JsonWith(200, vec![("Date", date)], jobs.to_string())
    });
    let found = look(&studio, &id).unwrap().found;
    assert_eq!(found.iter().map(|job| job.created_at).collect::<Vec<_>>(), [START.cast_signed() + 3601]);
}

#[test]
fn the_window_stays_when_the_clock_is_set_after_the_press() {
    // This computer is an hour late at the press and on time afterward.
    let studio = Studio::new();
    let on_time = |body: Value| Reply::JsonWith(200, vec![("Date", "Wed, 23 Dec 2026 11:00:00 GMT".to_owned())], body.to_string());
    studio.answer(move |request| match request.path.as_str() {
        COST => Some(on_time(json!({ "success": true, "cost_in_credits": 5 }))),
        GENERATE => Some(Reply::Raw(Vec::new())),
        RECENT => Some(on_time(json!({ "success": true, "jobs": [recent("a", 3601), recent("b", 1)] }))),
        _ => None,
    });
    let Submitted::Unsure(job) = studio.press().unwrap() else { panic!("unsure") };
    studio.clock.move_date(3600);
    let found = look(&studio, &job.id).unwrap().found;
    assert_eq!(found.iter().map(|job| job.created_at).collect::<Vec<_>>(), [START.cast_signed() + 3601]);
}

#[test]
fn a_job_that_another_picture_has_is_no_candidate() {
    let studio = Studio::new();
    let id = studio.write(json!({}));
    studio.always(RECENT, || recent_jobs(&[recent("needle_job", 1)]));
    let candidate = look(&studio, &id).unwrap().found.remove(0);
    let other = "2".repeat(32);
    studio.write(json!({ "id": other, "stage": "started", "job": "needle_job" }));
    assert!(look(&studio, &id).unwrap().found.is_empty());
    assert_eq!(studio.generator.adopt(&id, &candidate, Actor::Person).unwrap_err().kind, ErrorKind::InvalidRequest);
    assert_eq!(studio.state(&id), JobState::Unsure);

    // The system does not give the other record now, and that one can still have this job.
    let file = studio.dir().join(format!("{other}.json"));
    std::fs::remove_file(&file).unwrap();
    std::fs::create_dir(&file).unwrap();
    let refused = studio.generator.adopt(&id, &candidate, Actor::Person).unwrap_err();
    assert!(refused.kind == ErrorKind::Storage && refused.message.contains(&other), "{refused:?}");
    assert_eq!(studio.state(&id), JobState::Unsure);
    // A damaged record holds up nothing.
    std::fs::remove_dir(&file).unwrap();
    std::fs::write(&file, "{").unwrap();
    studio.generator.adopt(&id, &candidate, Actor::Person).unwrap();
}

#[test]
fn a_candidate_answers_only_the_question_it_was_found_for() {
    let studio = Studio::new();
    let (one, two) = (studio.write(json!({})), studio.write(json!({ "id": "2".repeat(32) })));
    studio.always(RECENT, || recent_jobs(&[recent("needle_job", 1)]));
    let candidate = look(&studio, &one).unwrap().found.remove(0);
    assert_eq!(studio.generator.adopt(&two, &candidate, Actor::Person).unwrap_err().kind, ErrorKind::InvalidRequest);
    assert_eq!((studio.state(&one), studio.state(&two)), (JobState::Unsure, JobState::Unsure));
    studio.generator.adopt(&one, &candidate, Actor::Person).unwrap();
}

#[test]
fn an_adopted_job_is_followed_to_its_picture() {
    let studio = Studio::new();
    let id = studio.write(json!({}));
    studio.always(RECENT, || recent_jobs(&[recent("needle_job", 1)]));
    let candidate = look(&studio, &id).unwrap().found.remove(0);
    assert_eq!(studio.generator.adopt(&id, &candidate, Actor::Automation).unwrap_err().kind, ErrorKind::InvalidRequest);
    assert_eq!(studio.state(&id), JobState::Unsure);

    let adopted = studio.generator.adopt(&id, &candidate, Actor::Person).unwrap();
    assert_eq!(adopted.state, JobState::Making { percent: None });
    assert_eq!(studio.generator.adopt(&id, &candidate, Actor::Person).unwrap_err().kind, ErrorKind::InvalidRequest);
    assert!(matches!(studio.follow(&id).state, JobState::Ready { .. }));
    assert_eq!(studio.paid(), 0);
}

#[test]
fn only_an_open_question_has_candidates_and_an_answer() {
    let studio = Studio::new();
    let id = studio.write(json!({ "stage": "refused", "failure": "refused" }));
    assert_eq!(studio.state(&id), JobState::Failed(Failure::Refused));
    assert_eq!(look(&studio, &id).unwrap_err().kind, ErrorKind::InvalidRequest);
    assert_eq!(studio.records.allow_new_try(&id, Actor::Person).unwrap_err().kind, ErrorKind::InvalidRequest);
    let open = studio.write(json!({}));
    assert_eq!(studio.records.allow_new_try(&open, Actor::Automation).unwrap_err().kind, ErrorKind::InvalidRequest);
    assert_eq!(studio.state(&open), JobState::Unsure);
    assert_eq!(studio.asked(RECENT), 0);
}

#[test]
fn an_unknown_balance_is_left_open() {
    let studio = Studio::new();
    let id = studio.write(json!({ "balance": 40 }));
    studio.always(CREDITS, || crate::fake::status(500));
    let nothing = look(&studio, &id).unwrap();
    assert_eq!((nothing.found.len(), nothing.balance_was, nothing.balance_now), (0, 40, None));
}
