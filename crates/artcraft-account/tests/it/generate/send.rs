//! The one request that costs credits, and everything that has to stop it.
use super::*;
use crate::craft_id::{Id, TOKEN};
use crate::fake::{START, busy, cut_off, status};
use craft_artcraft_account::generate::Failure;
use craft_artcraft_account::{Clock, ErrorKind};
use std::fs::File;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// What [`Submitted`] says, without the job.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Outcome {
    Started,
    NotEnoughCredits,
    SignInEnded,
    Refused,
    Unsure,
}

fn outcome(submitted: &Submitted) -> Outcome {
    match submitted {
        Submitted::Started(_) => Outcome::Started,
        Submitted::NotEnoughCredits => Outcome::NotEnoughCredits,
        Submitted::SignInEnded => Outcome::SignInEnded,
        Submitted::Refused(job) => {
            assert_eq!(job.state, JobState::Failed(Failure::Refused));
            Outcome::Refused
        }
        Submitted::Unsure(job) => {
            assert_eq!(job.state, JobState::Unsure);
            Outcome::Unsure
        }
        other => panic!("{other:?}"),
    }
}

fn with_message(code: u16, message: &str) -> Reply {
    Reply::Json(code, json!({ "success": false, "error_code": code, "message": message }).to_string())
}

fn bare(code: u16) -> Reply {
    Reply::Json(code, "<html>no</html>".to_owned())
}

#[test]
fn every_answer_has_one_meaning_and_no_request_goes_out_twice() {
    type Case = (&'static str, fn() -> Reply, Outcome);
    let cases: [Case; 25] = [
        ("started", || json(r#"{"success":true,"inference_job_token":"needle_job"}"#), Outcome::Started),
        ("400", || with_message(400, "no"), Outcome::Refused),
        ("a repeated identifier", || with_message(400, "repeated idempotency token"), Outcome::Unsure),
        ("401", || status(401), Outcome::SignInEnded),
        ("402", || status(402), Outcome::NotEnoughCredits),
        ("400 of a proxy", || bare(400), Outcome::Unsure),
        ("401 of a proxy", || bare(401), Outcome::Unsure),
        ("402 of a proxy", || bare(402), Outcome::Unsure),
        ("402 with another body", || Reply::Json(402, "{}".to_owned()), Outcome::Unsure),
        ("403", || status(403), Outcome::Unsure),
        ("404", || status(404), Outcome::Unsure),
        ("429", || busy("1"), Outcome::Unsure),
        ("500", || status(500), Outcome::Unsure),
        ("502", || bare(502), Outcome::Unsure),
        ("504", || bare(504), Outcome::Unsure),
        ("a redirect", || Reply::JsonWith(307, vec![("Location", "/elsewhere".to_owned())], String::new()), Outcome::Unsure),
        ("a cut-off answer", cut_off, Outcome::Unsure),
        ("a page", || json("<html>hello</html>"), Outcome::Unsure),
        ("no token", || json(r#"{"success":true}"#), Outcome::Unsure),
        ("an empty token", || json(r#"{"success":true,"inference_job_token":""}"#), Outcome::Unsure),
        ("a token that is a path", || json(r#"{"success":true,"inference_job_token":"a/../b"}"#), Outcome::Unsure),
        ("success that is false", || json(r#"{"success":false,"inference_job_token":"needle_job"}"#), Outcome::Unsure),
        ("another success", || Reply::Json(202, r#"{"success":true,"inference_job_token":"needle_job"}"#.to_owned()), Outcome::Unsure),
        ("a closed connection", || Reply::Raw(Vec::new()), Outcome::Unsure),
        ("no end", || Reply::Held("{".to_owned()), Outcome::Unsure),
    ];
    for (name, answer, expected) in cases {
        let studio = Studio::with(|config| {
            if name == "no end" {
                config.generate_timeout = Duration::from_millis(200);
            }
        });
        studio.always(GENERATE, answer);
        let submitted = studio.press().unwrap();
        assert_eq!(outcome(&submitted), expected, "{name}");
        assert_eq!(studio.paid(), 1, "{name}");
        assert_eq!(studio.asked("/elsewhere"), 0, "{name}");
        let left = studio.records.jobs().unwrap().jobs.len();
        assert_eq!(left, usize::from(!matches!(expected, Outcome::NotEnoughCredits | Outcome::SignInEnded)), "{name}: records");
        if expected == Outcome::Unsure {
            let id = studio.records.jobs().unwrap().jobs[0].id.clone();
            assert_eq!(studio.press().unwrap_err(), NotSent::Unanswered(id.clone()), "{name}");
            let after = studio.generator.advance(&id, &CancelToken::new()).unwrap();
            assert_eq!((after.job.state, after.next), (JobState::Unsure, None), "{name}");
            assert_eq!(studio.paid(), 1, "{name}: still one");
        }
    }
}

#[test]
fn the_record_is_on_the_disk_when_the_request_arrives() {
    let studio = Studio::new();
    let dir = studio.dir();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = Arc::clone(&seen);
    studio.answer(move |request| {
        if request.path == GENERATE {
            let id = request.body_json()["idempotency_token"].as_str().unwrap().to_owned();
            let record: Value =
                std::fs::read(dir.join(format!("{id}.json"))).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default();
            log.lock().unwrap().push((record["stage"].clone(), record["description"].clone(), record["price"].clone()));
        }
        None
    });
    studio.started();
    assert_eq!(*seen.lock().unwrap(), [(json!("sending"), json!("A red fox"), json!(5))]);
}

#[test]
fn the_paid_request_has_the_settings_of_the_price_and_nothing_else() {
    let studio = Studio::new();
    let wide = Settings { shape: Shape::SixteenByNine, size: Size::TwoK, ..settings() };
    let quote = studio.generator.quote(&wide, &CancelToken::new()).unwrap();
    assert_eq!((quote.credits(), quote.settings()), (5, &wide));
    let approval = quote.approve("A red fox", Some(Permission::Once), Actor::Person).unwrap();
    assert!(matches!(studio.submit(approval).unwrap(), Submitted::Started(_)));

    let common = json!({ "model": "nano_banana_3", "aspect_ratio": "wide_sixteen_by_nine", "resolution": "two_k", "image_batch_count": 1 });
    for price in studio.requests_to(COST) {
        assert_eq!(price.body_json(), common);
        assert_eq!(price.header("session"), None);
    }
    let paid = studio.requests_to(GENERATE).remove(0);
    let mut body = paid.body_json();
    let id = body.as_object_mut().unwrap().remove("idempotency_token").unwrap();
    assert_eq!(body.as_object_mut().unwrap().remove("prompt"), Some(json!("A red fox")));
    assert_eq!(body, common);
    assert!(id.as_str().is_some_and(|id| id.len() == 32 && id.bytes().all(|b| b.is_ascii_alphanumeric())));
    assert_eq!(paid.header("session"), Some(SESSION));
}

#[test]
fn each_press_has_its_own_identifier() {
    let studio = Studio::new();
    for _ in 0..2 {
        let job = studio.started();
        studio.records.stop_waiting(&job.id).unwrap();
    }
    let ids: Vec<Value> = studio.requests_to(GENERATE).iter().map(|request| request.body_json()["idempotency_token"].clone()).collect();
    assert_eq!(ids.len(), 2);
    assert_ne!(ids[0], ids[1]);
}

#[test]
fn only_a_person_with_a_description_and_a_permission_can_approve() {
    let studio = Studio::new();
    let quote = studio.quote();
    let once = Some(Permission::Once);
    let refused = |text: &str, permission, actor| quote.approve(text, permission, actor).unwrap_err();
    let automation = refused("A red fox", once, Actor::Automation);
    assert_eq!(automation, NotSent::Automation);
    assert_eq!(automation.to_string(), "Only the person using the app can spend ArtCraft credits.");
    assert_eq!(refused("", once, Actor::Person), NotSent::BadDescription { over_by: None });
    assert_eq!(refused(" \n", once, Actor::Person), NotSent::BadDescription { over_by: None });
    assert_eq!(refused(&"\u{e9}".repeat(10_002), once, Actor::Person), NotSent::BadDescription { over_by: Some(2) });
    let later = SystemTime::now() + Duration::from_secs(3600);
    for permission in [None, Some(Permission::Until(later)), Some(Permission::Always)] {
        assert_eq!(refused("A red fox", permission, Actor::Person), NotSent::NoPermission);
    }
    quote.approve(&"\u{e9}".repeat(10_000), once, Actor::Person).unwrap();
    assert_eq!(studio.paid(), 0);
}

#[test]
fn the_model_can_have_its_own_limit_for_a_description() {
    let studio = Studio::new();
    let mut short = model("nano_banana_3");
    short["text_prompt_max_length"] = json!(3);
    studio.always(MODELS, move || model_list(std::slice::from_ref(&short)));
    let over = studio.quote().approve("a fox", Some(Permission::Once), Actor::Person).unwrap_err();
    assert_eq!(over, NotSent::BadDescription { over_by: Some(2) });
}

/// Presses with the usual answers, then lets `answer` give others before the request.
fn refused_after(answer: impl Fn(&Recorded) -> Option<Reply> + Send + Sync + 'static) -> NotSent {
    let studio = Studio::new();
    let approval = studio.approval();
    studio.answer(answer);
    let refused = studio.submit(approval).unwrap_err();
    assert_eq!(studio.paid(), 0, "{refused:?}");
    assert!(studio.records.jobs().unwrap().jobs.is_empty(), "no record is left");
    refused
}

fn only(path: &'static str, answer: fn() -> Reply) -> impl Fn(&Recorded) -> Option<Reply> + Send + Sync {
    move |request| (request.path == path).then(answer)
}

#[test]
fn a_changed_price_voids_the_approval() {
    assert_eq!(refused_after(only(COST, || price(7))), NotSent::PriceChanged { was: 5, now: 7 });
    assert_eq!(refused_after(only(COST, || price(3))), NotSent::PriceChanged { was: 5, now: 3 });
}

#[test]
fn another_account_voids_the_approval() {
    let other = || json(r#"{"success":true,"logged_in":true,"user":{"user_token":"user_2","username":"mira"}}"#);
    assert_eq!(refused_after(only(CHECK, other)), NotSent::OtherAccount);

    // The price was asked for with the records of one account, and the generator has those of another.
    let studio = Studio::new();
    let noor = Account::new("user_2", "noor");
    let theirs = studio.account.generator(&session(), &studio.records_of(&noor));
    let refused = theirs.submit(studio.approval(), &CancelToken::new()).unwrap_err();
    assert_eq!((refused, studio.paid()), (NotSent::OtherAccount, 0));
}

#[test]
fn a_changed_setting_needs_another_price_and_another_press() {
    let studio = Studio::new();
    studio.answer(|request| {
        let large = request.path == COST && request.body_json()["resolution"] == "two_k";
        large.then(|| price(9))
    });
    let approval = studio.approval();
    // The person chooses a larger picture after the press. The approval stays that of the small one.
    let large = Settings { size: Size::TwoK, ..settings() };
    assert_eq!(studio.generator.quote(&large, &CancelToken::new()).unwrap().credits(), 9);
    assert!(matches!(studio.submit(approval).unwrap(), Submitted::Started(job) if job.price == 5 && job.settings == settings()));
    assert_eq!(studio.requests_to(GENERATE)[0].body_json()["resolution"], "one_k");
}

#[test]
fn a_setting_that_is_no_longer_offered_voids_the_approval() {
    let studio = Studio::new();
    let approval = studio.approval();
    studio.always(MODELS, || {
        let mut small = model("nano_banana_3");
        small["resolution_options"] = json!(["two_k"]);
        model_list(&[small])
    });
    studio.generator.models(&CancelToken::new()).unwrap();
    let asked = studio.asked(COST);
    let refused = studio.submit(approval).unwrap_err();
    assert!(matches!(&refused, NotSent::PriceUnknown(error) if error.kind == ErrorKind::InvalidRequest), "{refused:?}");
    assert_eq!((studio.asked(COST), studio.paid()), (asked, 0));
}

#[test]
fn nothing_is_sent_without_a_price_a_balance_a_session_and_a_connection() {
    let unknown = refused_after(only(COST, || json(r#"{"success":true,"is_free":true,"is_unlimited":true}"#)));
    assert!(matches!(unknown, NotSent::PriceUnknown(_)), "{unknown:?}");
    let unknown = refused_after(only(COST, || status(500)));
    assert!(matches!(unknown, NotSent::PriceUnknown(_)), "{unknown:?}");
    let unknown = refused_after(only(CREDITS, || status(500)));
    assert!(matches!(unknown, NotSent::BalanceUnknown(_)), "{unknown:?}");
    let low = || json(r#"{"success":true,"free_credits":0,"monthly_credits":4,"banked_credits":0,"sum_total_credits":4}"#);
    assert_eq!(refused_after(only(CREDITS, low)), NotSent::NotEnough { price: 5, balance: 4 });
    assert_eq!(refused_after(only(CHECK, || json(r#"{"success":true,"logged_in":false}"#))), NotSent::SignedOut);
    assert_eq!(refused_after(only(CHECK, || status(401))), NotSent::SignedOut);
    assert_eq!(refused_after(only(CREDITS, || status(401))), NotSent::SignedOut);
    for path in [CHECK, COST, CREDITS] {
        let lost = refused_after(only(path, || Reply::Raw(Vec::new())));
        assert!(matches!(lost, NotSent::Unreachable(_)), "{path}: {lost:?}");
    }
    let broken = refused_after(only(CHECK, || status(500)));
    assert!(matches!(broken, NotSent::Unreachable(_)), "{broken:?}");
}

#[test]
fn a_picture_uses_the_renewed_craft_id_token_or_is_not_sent() {
    for renewal_fails in [false, true] {
        let id = Id::new();
        let (_, session) = id.signed_in();
        let studio = Studio::with(|config| config.craft_id = Some(id.client()));
        studio.clock.pause(Duration::from_secs(360), None);
        let approval = studio.approval();
        let generator = studio.account.generator(&session, &studio.records);
        studio.answer(|request| {
            (request.path == CHECK && request.header("authorization") == Some("Bearer needle-access-1")).then(|| signed_in("mira"))
        });
        if renewal_fails {
            id.next_answer(json("{}"));
        }
        let result = generator.submit(approval, &CancelToken::new());
        assert_eq!(id.asked(TOKEN), 2);
        if renewal_fails {
            assert!(matches!(result, Err(NotSent::Unreachable(error)) if error.kind == ErrorKind::Provider));
            assert_eq!(studio.paid(), 0);
        } else {
            assert!(matches!(result, Ok(Submitted::Started(_))));
            let requests = studio.requests_to(GENERATE);
            assert_eq!(requests.len(), 1);
            assert_eq!(requests[0].header("authorization"), Some("Bearer needle-access-1"));
        }
    }
}

/// The access token ends after the last question, and Craft ID no longer renews it.
#[test]
fn a_craft_id_session_that_ends_right_before_the_request_is_signed_out() {
    let id = Id::new();
    let (_, session) = id.signed_in();
    let studio = Studio::with(|config| config.craft_id = Some(id.client()));
    studio.clock.pause(Duration::from_secs(230), None);
    let approval = studio.approval();
    let clock = studio.clock.clone();
    studio.answer(move |request| match request.path.as_str() {
        CHECK => Some(signed_in("mira")),
        CREDITS => {
            clock.pause(Duration::from_secs(50), None);
            None
        }
        _ => None,
    });
    id.next_answer(Reply::Json(400, r#"{"error":"invalid_grant"}"#.to_owned()));
    let result = studio.account.generator(&session, &studio.records).submit(approval, &CancelToken::new());
    assert_eq!(result.unwrap_err(), NotSent::SignedOut);
    assert_eq!((id.asked(TOKEN), studio.paid()), (2, 0));
}

#[test]
fn a_free_picture_needs_no_credits() {
    let studio = Studio::new();
    studio.answer(|request| match request.path.as_str() {
        COST => Some(price(0)),
        CREDITS => Some(json(r#"{"success":true,"free_credits":0,"monthly_credits":0,"banked_credits":0,"sum_total_credits":0}"#)),
        _ => None,
    });
    assert_eq!(studio.started().price, 0);
}

#[test]
fn a_dead_address_leaves_no_record() {
    let closed = Server::closed();
    let studio = Studio::with(|config| config.base = closed.url.clone());
    let kind = studio.generator.quote(&settings(), &CancelToken::new()).unwrap_err().kind;
    assert_eq!(kind, ErrorKind::Network);
    // The connection is there for the price and gone for the press.
    let online = Studio::new();
    let approval = online.approval();
    let mut config = AccountConfig::new(closed.url.as_str());
    config.clock = online.clock.clone();
    let offline = ArtCraftAccount::new(config).unwrap().generator(&session(), &online.records);
    let refused = offline.submit(approval, &CancelToken::new()).unwrap_err();
    assert!(matches!(&refused, NotSent::Unreachable(error) if error.kind == ErrorKind::Network), "{refused:?}");
    assert!(online.records.jobs().unwrap().jobs.is_empty());
}

#[test]
fn a_connection_that_is_gone_for_the_request_itself_leaves_no_question() {
    let studio = Studio::new();
    let approval = studio.approval();
    let close = studio.server.closer();
    studio.answer(move |request| {
        if request.path == CREDITS {
            close();
        }
        None
    });
    let refused = studio.submit(approval).unwrap_err();
    assert!(matches!(&refused, NotSent::Unreachable(error) if error.kind == ErrorKind::Network), "{refused:?}");
    assert_eq!(studio.asked(CREDITS), 1, "the questions before it were answered");
    assert!(studio.records.jobs().unwrap().jobs.is_empty());
}

#[test]
fn an_approval_lasts_a_minute_by_both_clocks() {
    let studio = Studio::new();
    let approval = studio.approval();
    studio.clock.pause(Duration::from_secs(60), None);
    assert!(matches!(studio.submit(approval).unwrap(), Submitted::Started(_)));

    let old: [fn(&Studio); 3] = [
        |studio| studio.clock.pause(Duration::from_secs(61), None),
        // The computer slept for a day, and its other clock stood still.
        |studio| studio.clock.move_date(24 * 60 * 60),
        |studio| studio.clock.move_date(-1),
    ];
    for wait in old {
        let studio = Studio::new();
        let approval = studio.approval();
        wait(&studio);
        let before = studio.server.count();
        assert_eq!(studio.submit(approval).unwrap_err(), NotSent::ApprovalTooOld);
        assert_eq!(studio.server.count(), before, "nothing at all is asked");
    }

    // The minute ends while ArtCraft is asked.
    for path in [CHECK, COST, CREDITS] {
        let studio = Studio::new();
        let approval = studio.approval();
        let clock = studio.clock.clone();
        studio.answer(move |request| {
            if request.path == path {
                clock.pause(Duration::from_secs(61), None);
            }
            None
        });
        assert_eq!(studio.submit(approval).unwrap_err(), NotSent::ApprovalTooOld, "{path}");
        assert_eq!((studio.paid(), studio.records.jobs().unwrap().jobs.len()), (0, 0), "{path}");
    }
}

#[test]
fn an_approval_for_one_time_does_not_rest_on_the_saved_permission() {
    let studio = Studio::new();
    studio.records.allow(Permission::Always, studio.clock.date(), Actor::Person).unwrap();
    let approval = studio.approval();
    studio.records.forbid().unwrap();
    assert!(matches!(studio.submit(approval).unwrap(), Submitted::Started(_)));
    assert_eq!(studio.paid(), 1);
}

#[test]
fn the_longest_description_fits_into_the_record() {
    let studio = Studio::new();
    studio.answer(|request| match request.path.as_str() {
        MODELS => {
            let mut long = model("nano_banana_3");
            long["text_prompt_max_length"] = json!(300_000);
            Some(model_list(&[long]))
        }
        GENERATE => Some(Reply::Raw(Vec::new())),
        _ => None,
    });
    assert_eq!(studio.generator.models(&CancelToken::new()).unwrap()[0].description_limit, Some(30_000));
    let quote = studio.quote();
    let over = quote.approve(&"a".repeat(30_002), Some(Permission::Once), Actor::Person).unwrap_err();
    assert_eq!(over, NotSent::BadDescription { over_by: Some(2) });
    // No character takes more room in the file than this one.
    let approval = quote.approve(&"\u{1}".repeat(30_000), Some(Permission::Once), Actor::Person).unwrap();
    let Submitted::Unsure(job) = studio.submit(approval).unwrap() else { panic!("unsure") };
    assert_eq!(studio.records.jobs().unwrap().unreadable, 0);
    assert_eq!(studio.press().unwrap_err(), NotSent::Unanswered(job.id));
    assert_eq!(studio.paid(), 1);
}

#[test]
fn a_permission_that_ended_or_was_taken_back_voids_the_approval() {
    let studio = Studio::new();
    let now = studio.clock.date();
    studio.records.allow(Permission::Until(now + Duration::from_secs(30)), now, Actor::Person).unwrap();
    let approval = studio.quote().approve("A red fox", None, Actor::Person).unwrap();
    studio.clock.pause(Duration::from_secs(30), None);
    assert_eq!(studio.submit(approval).unwrap_err(), NotSent::NoPermission);

    studio.records.allow(Permission::Always, now, Actor::Person).unwrap();
    let approval = studio.quote().approve("A red fox", None, Actor::Person).unwrap();
    studio.records.forbid().unwrap();
    assert_eq!(studio.submit(approval).unwrap_err(), NotSent::NoPermission);

    // It is taken back while ArtCraft is asked for the balance.
    studio.records.allow(Permission::Always, now, Actor::Person).unwrap();
    let approval = studio.quote().approve("A red fox", None, Actor::Person).unwrap();
    let records = studio.records.clone();
    studio.answer(move |request| {
        if request.path == CREDITS {
            records.forbid().unwrap();
        }
        None
    });
    assert_eq!(studio.submit(approval).unwrap_err(), NotSent::NoPermission);
    assert_eq!(studio.paid(), 0);
}

#[test]
fn a_cancel_works_until_the_request_goes_out() {
    let studio = Studio::new();
    let cancel = CancelToken::new();
    cancel.cancel();
    assert_eq!(studio.generator.submit(studio.approval(), &cancel).unwrap_err(), NotSent::Cancelled);

    for path in [CHECK, COST, CREDITS] {
        let approval = studio.approval();
        let cancel = CancelToken::new();
        let stop = cancel.clone();
        studio.answer(move |request| {
            if request.path == path {
                stop.cancel();
            }
            None
        });
        assert_eq!(studio.generator.submit(approval, &cancel).unwrap_err(), NotSent::Cancelled, "{path}");
        studio.answer(|_| None);
    }
    assert_eq!(studio.paid(), 0);

    let approval = studio.approval();
    let cancel = CancelToken::new();
    let stop = cancel.clone();
    studio.answer(move |request| {
        if request.path == GENERATE {
            stop.cancel();
        }
        None
    });
    assert!(matches!(studio.generator.submit(approval, &cancel).unwrap(), Submitted::Started(_)), "the answer still counts");
    assert_eq!(studio.paid(), 1);
}

#[test]
fn an_open_question_holds_up_the_next_picture_whoever_looks_at_it() {
    let studio = Studio::new();
    let id = studio.write(json!({}));
    let lock = File::create(studio.dir().join(format!("{ID}.lock"))).unwrap();
    assert_eq!(studio.press().unwrap_err(), NotSent::Unanswered(id.clone()));
    lock.lock().unwrap();
    assert_eq!(studio.press().unwrap_err(), NotSent::Unanswered(id.clone()));
    lock.unlock().unwrap();
    lock.lock_shared().unwrap();
    assert_eq!(studio.press().unwrap_err(), NotSent::Unanswered(id.clone()));
    lock.unlock().unwrap();
    assert_eq!(studio.paid(), 0);

    studio.records.allow_new_try(&id, Actor::Person).unwrap();
    studio.started();
    assert_eq!(studio.paid(), 1);
}

#[test]
fn one_window_at_a_time_can_send() {
    let studio = Studio::new();
    let lock = File::create(studio.dir().join("send.lock")).unwrap();
    lock.lock().unwrap();
    assert_eq!(studio.press().unwrap_err(), NotSent::Busy);
    lock.unlock().unwrap();
    assert_eq!(studio.paid(), 0);
    studio.started();
}

#[test]
fn a_press_while_another_one_is_being_checked_sends_nothing() {
    let studio = Studio::new();
    let second = studio.restarted();
    let (mine, theirs) = (studio.approval(), Mutex::new(Some(studio.approval())));
    let refused = Arc::new(Mutex::new(None));
    let result = Arc::clone(&refused);
    // The first press has no record yet, so only the lock tells the second one about it.
    studio.answer(move |request| {
        if request.path == COST {
            let approval = theirs.lock().unwrap().take();
            if let Some(approval) = approval {
                let submitted = second.submit(approval, &CancelToken::new());
                *result.lock().unwrap() = Some(submitted);
            }
        }
        None
    });
    assert!(matches!(studio.submit(mine).unwrap(), Submitted::Started(_)));
    assert_eq!(studio.paid(), 1);
    assert_eq!(refused.lock().unwrap().take(), Some(Err(NotSent::Busy)));
}

#[test]
fn a_request_on_its_way_cannot_be_given_up() {
    let studio = Studio::new();
    let records = studio.records.clone();
    let refused = Arc::new(Mutex::new(None));
    let result = Arc::clone(&refused);
    studio.answer(move |request| {
        if request.path == GENERATE {
            let id = JobId::parse(request.body_json()["idempotency_token"].as_str().unwrap()).unwrap();
            *result.lock().unwrap() = Some(records.allow_new_try(&id, Actor::Person).map_err(|error| error.kind));
        }
        None
    });
    studio.started();
    assert_eq!(refused.lock().unwrap().take(), Some(Err(ErrorKind::InvalidRequest)));
    assert_eq!(studio.press().unwrap_err(), NotSent::Busy);
}

#[test]
fn a_record_that_the_system_does_not_give_holds_up_the_next_picture() {
    for (stage, expected) in [("sending", "asks"), ("started", "waits"), ("refused", "goes on")] {
        let studio = Studio::new();
        let id = studio.write(json!({ "stage": stage, "job": "needle_job" }));
        let file = studio.dir().join(format!("{ID}.json"));
        let aside = studio.folder.path().join("aside");
        std::fs::rename(&file, &aside).unwrap();
        // Reading a folder as a file is an error of the system on every platform.
        std::fs::create_dir(&file).unwrap();
        let refused = studio.press().unwrap_err();
        assert!(matches!(&refused, NotSent::Record(error) if error.kind == ErrorKind::Storage && error.message.contains(ID)), "{stage}: {refused:?}");
        assert_eq!(studio.paid(), 0, "{stage}");

        std::fs::remove_dir(&file).unwrap();
        std::fs::rename(&aside, &file).unwrap();
        let after = match studio.press() {
            Ok(_) => "goes on",
            Err(NotSent::Unanswered(theirs)) if theirs == id => "asks",
            Err(NotSent::Busy) => "waits",
            Err(other) => panic!("{stage}: {other:?}"),
        };
        assert_eq!(after, expected, "{stage}");
    }
}

#[test]
fn a_press_in_a_second_window_waits_until_the_person_stops_waiting() {
    let studio = Studio::new();
    let second = studio.restarted();
    let (theirs, first) = (studio.approval(), studio.started());
    assert!(first.waiting);
    assert_eq!(second.submit(theirs, &CancelToken::new()).unwrap_err(), NotSent::Busy);
    assert_eq!(studio.paid(), 1);

    studio.records.stop_waiting(&first.id).unwrap();
    assert!(matches!(second.submit(studio.approval(), &CancelToken::new()).unwrap(), Submitted::Started(_)));
    assert_eq!(studio.paid(), 2);
}

#[test]
fn nothing_is_sent_when_the_records_cannot_be_written() {
    let studio = Studio::new();
    let approval = studio.approval();
    // A file stands where the folder has to be.
    std::fs::write(studio.folder.path().join("records"), "").unwrap();
    let refused = studio.submit(approval).unwrap_err();
    assert!(matches!(&refused, NotSent::Record(error) if error.kind == ErrorKind::Storage), "{refused:?}");
    assert_eq!(studio.paid(), 0);
}

#[test]
fn no_refusal_speaks_of_a_charge() {
    let error = || Error::new(ErrorKind::Provider, "no answer");
    let id = JobId::parse(ID).unwrap();
    let all = [
        NotSent::Automation,
        NotSent::NoPermission,
        NotSent::BadDescription { over_by: None },
        NotSent::BadDescription { over_by: Some(1) },
        NotSent::PriceChanged { was: 5, now: 7 },
        NotSent::PriceUnknown(error()),
        NotSent::NotEnough { price: 5, balance: 3 },
        NotSent::BalanceUnknown(error()),
        NotSent::SignedOut,
        NotSent::OtherAccount,
        NotSent::ApprovalTooOld,
        NotSent::Unanswered(id),
        NotSent::Busy,
        NotSent::Record(error()),
        NotSent::Unreachable(error()),
        NotSent::Cancelled,
    ];
    for refused in all {
        assert!(!refused.to_string().contains("charge"), "{refused}");
    }
}

#[test]
fn the_job_says_what_was_asked_for() {
    let studio = Studio::new();
    let job = studio.started();
    assert_eq!((job.description.as_str(), job.model_name.as_str(), job.price), ("A red fox", "Three", 5));
    assert_eq!((job.pressed_at.unsigned_abs(), job.waiting, job.unsaved), (START, true, false));
    assert_eq!(studio.clock.date(), UNIX_EPOCH + Duration::from_secs(START));
    let saved = studio.read(&job.id);
    assert_eq!((&saved["stage"], &saved["job"], &saved["balance"]), (&json!("started"), &json!("needle_job"), &json!(512)));
}
