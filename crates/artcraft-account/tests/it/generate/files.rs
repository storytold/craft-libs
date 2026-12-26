//! Marking a picture private, and the file.
use super::*;
use crate::fake::{busy, status};
use craft_artcraft_account::generate::{Privacy, SaveProblem};
use craft_artcraft_account::{Clock, ErrorKind};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc;
use std::time::Duration;

impl Studio {
    /// A picture that is finished at ArtCraft, and `answer` for the rest of the way.
    fn finished(answer: impl Fn(&Recorded) -> Option<Reply> + Send + Sync + 'static) -> (Self, JobId) {
        let studio = Self::new();
        let id = studio.started().id;
        studio.answer(answer);
        (studio, id)
    }

    fn again(&self, id: &JobId, folder: Option<&Path>) -> Result<Job, Error> {
        self.generator.download_again(id, folder, &CancelToken::new())
    }
}

fn only(path: &'static str, answer: impl Fn() -> Reply + Send + Sync + 'static) -> impl Fn(&Recorded) -> Option<Reply> + Send + Sync {
    move |request| (request.path == path).then(&answer)
}

const NOT_DOWNLOADED: JobState = JobState::Finished { why: Some(SaveProblem::Download) };

#[test]
fn a_picture_that_cannot_be_made_private_is_saved_all_the_same() {
    let (studio, id) = Studio::finished(only(PRIVATE, || status(500)));
    let done = studio.advance(&id).unwrap();
    assert!(matches!(done.job.state, JobState::Ready { .. }));
    assert_eq!((done.job.private, done.next), (Privacy::Failed, None));
    assert_eq!(studio.asked(PRIVATE), 3);

    studio.advance(&id).unwrap();
    assert_eq!(studio.asked(PRIVATE), 3, "not again until the next start");
    assert_eq!(studio.generator.make_private(&id, &CancelToken::new()).unwrap().private, Privacy::Failed);
    assert_eq!(studio.asked(PRIVATE), 6, "the person asked");

    studio.answer(|_| None);
    let next_start = studio.restarted();
    assert_eq!(next_start.unfinished().unwrap(), std::slice::from_ref(&id));
    assert_eq!(next_start.advance(&id, &CancelToken::new()).unwrap().job.private, Privacy::Private);
    assert_eq!((studio.asked(PRIVATE), studio.asked(FILE)), (7, 1));
}

#[test]
fn a_mark_that_is_not_in_the_record_is_made_again() {
    let (studio, id) = Studio::finished(only(PRIVATE, || status(500)));
    assert_eq!(studio.advance(&id).unwrap().job.private, Privacy::Failed);
    let next_start = studio.restarted();
    let mend = studio.unreadable_during(&id, PRIVATE, || None);
    assert_eq!(next_start.advance(&id, &CancelToken::new()).unwrap_err().kind, ErrorKind::Damaged);
    mend();
    studio.answer(|_| None);
    assert_eq!(next_start.advance(&id, &CancelToken::new()).unwrap().job.private, Privacy::Private);
}

#[test]
fn a_saved_picture_that_is_not_in_the_record_is_not_downloaded_again() {
    let studio = Studio::new();
    let id = studio.started().id;
    let mend = studio.unreadable_during(&id, FILE, || None);
    assert_eq!(studio.advance(&id).unwrap_err().kind, ErrorKind::Damaged);
    mend();
    studio.answer(|_| None);
    let JobState::Ready { file } = studio.advance(&id).unwrap().job.state else { panic!("saved") };
    assert_eq!((studio.pictures().len(), studio.asked(FILE)), (1, 1));
    assert_eq!(file.canonicalize().unwrap(), studio.pictures()[0].canonicalize().unwrap());

    // The person asks for another copy, and each one is downloaded, also after one that is not in the record.
    let chosen = studio.folder.path().join("chosen");
    let mend = studio.unreadable_during(&id, FILE, || None);
    assert_eq!(studio.again(&id, Some(&chosen)).unwrap_err().kind, ErrorKind::Damaged);
    mend();
    studio.answer(|_| None);
    studio.again(&id, None).unwrap();
    assert_eq!((files_in(&chosen).len(), studio.pictures().len(), studio.asked(FILE)), (1, 2, 3));
}

#[test]
fn a_new_copy_that_fails_does_not_lose_the_picture_that_was_written() {
    let studio = Studio::new();
    let id = studio.started().id;
    let mend = studio.unreadable_during(&id, FILE, || None);
    assert_eq!(studio.advance(&id).unwrap_err().kind, ErrorKind::Damaged);
    mend();
    for answer in [|| status(404), || busy("60")] {
        studio.always(FILE, answer);
        assert!(studio.again(&id, None).is_err());
    }
    let asked = studio.asked(FILE);
    assert!(matches!(studio.advance(&id).unwrap().job.state, JobState::Ready { .. }));
    assert_eq!((studio.pictures().len(), studio.asked(FILE)), (1, asked));
}

#[test]
fn a_step_that_another_window_did_is_not_waited_for() {
    let marks = AtomicUsize::new(0);
    let (studio, id) = Studio::finished(move |request| match request.path.as_str() {
        PRIVATE if marks.fetch_add(1, Ordering::SeqCst) == 0 => Some(busy("60")),
        FILE => Some(busy("3000")),
        _ => None,
    });
    studio.advance(&id).unwrap();
    assert_eq!(studio.restarted().make_private(&id, &CancelToken::new()).unwrap().private, Privacy::Private);
    studio.clock.pause(Duration::from_secs(60), None);
    assert_eq!(studio.advance(&id).unwrap().next, Some(Duration::from_secs(2940)));
}

#[test]
fn a_second_try_can_make_it_private() {
    let tries = AtomicUsize::new(0);
    let (studio, id) = Studio::finished(move |request| (request.path == PRIVATE && tries.fetch_add(1, Ordering::SeqCst) == 0).then(|| status(502)));
    assert_eq!(studio.advance(&id).unwrap().job.private, Privacy::Private);
    assert_eq!(studio.asked(PRIVATE), 2);
}

#[test]
fn a_long_pause_that_artcraft_asks_for_is_waited_out() {
    for path in [PRIVATE, FILE] {
        let tries = AtomicUsize::new(0);
        let (studio, id) = Studio::finished(move |request| (request.path == path && tries.fetch_add(1, Ordering::SeqCst) < 2).then(|| busy("60")));
        let first = studio.advance(&id).unwrap();
        assert_eq!((first.next, first.job.private == Privacy::NotYet), (Some(Duration::from_secs(60)), path == PRIVATE), "{path}");
        studio.advance(&id).unwrap();
        assert_eq!(studio.asked(path), 1, "{path}: nothing is sent before the pause is over");
        let done = studio.follow(&id);
        assert!(matches!(done.state, JobState::Ready { .. }), "{path}: {done:?}");
        assert_eq!((done.private, studio.asked(path)), (Privacy::Private, 3), "{path}");

        // It has an end when every answer is the same.
        let (studio, id) = Studio::finished(only(path, || busy("60")));
        let done = studio.follow(&id);
        assert_eq!((done.private == Privacy::Failed, done.state == NOT_DOWNLOADED), (path == PRIVATE, path == FILE), "{path}: {done:?}");
        assert_eq!(studio.asked(path), 3, "{path}");
    }
}

#[test]
fn a_long_pause_after_a_press_is_waited_out_by_the_next_call() {
    let (studio, id) = Studio::finished(only(PRIVATE, || status(500)));
    assert_eq!(studio.advance(&id).unwrap().job.private, Privacy::Failed);
    studio.always(PRIVATE, || busy("60"));
    assert_eq!(studio.generator.make_private(&id, &CancelToken::new()).unwrap_err().kind, ErrorKind::RateLimited);
    studio.answer(|_| None);
    assert_eq!(studio.follow(&id).private, Privacy::Private);
}

#[test]
fn a_picture_for_a_chosen_folder_is_not_saved_somewhere_else_later() {
    let (studio, id) = Studio::finished(only(FILE, || status(500)));
    assert_eq!(studio.advance(&id).unwrap().job.state, NOT_DOWNLOADED);
    studio.always(FILE, || busy("60"));
    let chosen = studio.folder.path().join("chosen");
    assert_eq!(studio.again(&id, Some(&chosen)).unwrap_err().kind, ErrorKind::RateLimited);
    studio.answer(|_| None);
    let (asked, next) = (studio.asked(FILE), studio.advance(&id).unwrap());
    assert_eq!((next.job.state, next.next, studio.asked(FILE)), (NOT_DOWNLOADED, None, asked));
}

#[test]
fn a_pause_for_the_download_does_not_hold_up_marking_the_picture_private() {
    let marks = AtomicUsize::new(0);
    let (studio, id) = Studio::finished(move |request| match request.path.as_str() {
        PRIVATE if marks.fetch_add(1, Ordering::SeqCst) == 0 => Some(busy("60")),
        FILE => Some(busy("3000")),
        _ => None,
    });
    assert_eq!(studio.advance(&id).unwrap().next, Some(Duration::from_secs(60)));
    studio.clock.pause(Duration::from_secs(60), None);
    let second = studio.advance(&id).unwrap();
    assert_eq!((second.job.private, second.next), (Privacy::Private, Some(Duration::from_secs(2940))));
    assert_eq!(studio.asked(FILE), 1);
}

#[test]
fn a_press_does_not_end_a_download_that_waits_for_its_time() {
    let (studio, id) = Studio::finished(only(FILE, || busy("60")));
    studio.advance(&id).unwrap();
    assert_eq!(studio.again(&id, Some(studio.folder.path())).unwrap_err().kind, ErrorKind::RateLimited);
    assert_eq!(studio.advance(&id).unwrap().next, Some(Duration::from_secs(60)));
    studio.answer(|_| None);
    assert!(matches!(studio.follow(&id).state, JobState::Ready { .. }));
}

#[test]
fn a_canceled_call_leaves_no_failed_tries_behind() {
    let cancel = CancelToken::new();
    let (stop, marks) = (cancel.clone(), AtomicUsize::new(0));
    let (studio, id) = Studio::finished(only(PRIVATE, move || {
        if marks.fetch_add(1, Ordering::SeqCst) == 1 {
            stop.cancel();
        }
        status(500)
    }));
    assert_eq!(studio.generator.advance(&id, &cancel).unwrap_err().kind, ErrorKind::Cancelled);
    // The canceled work can hold the job a moment longer, and `follow` waits for that.
    assert_eq!(studio.follow(&id).private, Privacy::Failed);
    assert_eq!(studio.asked(PRIVATE), 5);
}

#[test]
fn a_mark_counts_as_failed_only_while_artcraft_can_be_reached() {
    for check in [200, 503] {
        let (studio, id) = Studio::finished(move |request| match request.path.as_str() {
            PRIVATE => Some(Reply::Raw(Vec::new())),
            CHECK if check == 503 && request.header("session").is_some() => Some(status(503)),
            _ => None,
        });
        assert_eq!(studio.advance(&id).unwrap().job.private, Privacy::Failed, "{check}");
        assert_eq!(studio.asked(PRIVATE), 3, "{check}");
    }

    let gone = Arc::new(AtomicUsize::new(0));
    let (studio, id) = Studio::finished(move |request| match request.path.as_str() {
        PRIVATE => {
            gone.store(1, Ordering::SeqCst);
            Some(Reply::Raw(Vec::new()))
        }
        CHECK if gone.load(Ordering::SeqCst) == 1 => Some(Reply::Raw(Vec::new())),
        _ => None,
    });
    assert_eq!(studio.advance(&id).unwrap_err().kind, ErrorKind::Network);
    assert_eq!(studio.records.job(&id).unwrap().unwrap().private, Privacy::NotYet);
}

#[test]
fn tries_that_failed_still_count_after_the_connection_was_gone() {
    let marks = Arc::new(AtomicUsize::new(0));
    let (studio, id) = Studio::finished(move |request| match request.path.as_str() {
        PRIVATE if marks.fetch_add(1, Ordering::SeqCst) < 2 => Some(busy("60")),
        // From the third mark on nothing is answered.
        PRIVATE => Some(Reply::Raw(Vec::new())),
        CHECK if marks.load(Ordering::SeqCst) > 2 => Some(Reply::Raw(Vec::new())),
        _ => None,
    });
    for _ in 0..2 {
        assert_eq!(studio.advance(&id).unwrap().next, Some(Duration::from_secs(60)));
        studio.clock.pause(Duration::from_secs(60), None);
    }
    assert_eq!(studio.advance(&id).unwrap_err().kind, ErrorKind::Network);
    assert_eq!(studio.records.job(&id).unwrap().unwrap().private, Privacy::NotYet, "this one is no failed try");

    studio.always(PRIVATE, || busy("60"));
    let last = studio.advance(&id).unwrap();
    assert_eq!((last.job.private, last.next), (Privacy::Failed, None), "two tries had failed before");
    assert_eq!(studio.asked(PRIVATE), 4);
}

#[test]
fn a_cancel_while_the_connection_goes_leaves_no_failed_tries_behind() {
    let cancel = CancelToken::new();
    let (stop, marks, is_gone) = (cancel.clone(), AtomicUsize::new(0), AtomicBool::new(false));
    let (studio, id) = Studio::finished(move |request| match request.path.as_str() {
        PRIVATE if marks.fetch_add(1, Ordering::SeqCst) == 2 => {
            is_gone.store(true, Ordering::SeqCst);
            stop.cancel();
            Some(Reply::Raw(Vec::new()))
        }
        PRIVATE => Some(status(500)),
        CHECK if is_gone.swap(false, Ordering::SeqCst) => Some(Reply::Raw(Vec::new())),
        _ => None,
    });
    assert_eq!(studio.generator.advance(&id, &cancel).unwrap_err().kind, ErrorKind::Cancelled);
    assert_eq!(studio.follow(&id).private, Privacy::Failed);
    assert_eq!(studio.asked(PRIVATE), 6, "three more");
}

#[test]
fn a_canceled_download_does_not_keep_the_job() {
    let cancel = CancelToken::new();
    let stop = cancel.clone();
    let (end, wait) = mpsc::channel::<()>();
    let wait = Mutex::new(wait);
    let (studio, id) = Studio::finished(only(FILE, move || {
        stop.cancel();
        // The time is only for a broken build, which would wait for this answer.
        let _ = wait.lock().unwrap().recv_timeout(Duration::from_secs(10));
        Reply::Raw(Vec::new())
    }));
    assert_eq!(studio.generator.advance(&id, &cancel).unwrap_err().kind, ErrorKind::Cancelled);
    // The first download has no answer yet.
    studio.answer(|_| None);
    assert!(matches!(studio.again(&id, None).unwrap().state, JobState::Ready { .. }));
    drop(end);
}

#[test]
fn a_refused_mark_asks_whether_the_session_ended() {
    let (studio, id) = Studio::finished(only(PRIVATE, || status(401)));
    assert_eq!(studio.advance(&id).unwrap().job.private, Privacy::Failed, "the session is good");
    assert_eq!(studio.asked(PRIVATE), 1);

    let marked = Arc::new(AtomicUsize::new(0));
    let (studio, id) = Studio::finished(move |request| match request.path.as_str() {
        PRIVATE => {
            marked.fetch_add(1, Ordering::SeqCst);
            Some(status(401))
        }
        CHECK if marked.load(Ordering::SeqCst) > 0 => Some(json(r#"{"success":true,"logged_in":false}"#)),
        _ => None,
    });
    assert_eq!(studio.advance(&id).unwrap_err().kind, ErrorKind::Auth);
    let job = studio.records.job(&id).unwrap().unwrap();
    assert_eq!(job.private, Privacy::NotYet);
    assert!(matches!(job.state, JobState::Ready { .. }), "the picture is saved first: {job:?}");
}

#[test]
fn a_picture_that_is_not_there_cannot_be_made_private() {
    let (studio, id) = Studio::finished(only(PRIVATE, || status(404)));
    assert_eq!(studio.advance(&id).unwrap().job.private, Privacy::Failed);
    assert_eq!(studio.asked(PRIVATE), 1);
    let making = studio.write(json!({ "stage": "started", "job": "another" }));
    assert_eq!(studio.generator.make_private(&making, &CancelToken::new()).unwrap_err().kind, ErrorKind::InvalidRequest);
}

#[test]
fn a_computer_without_a_connection_has_not_failed_to_make_it_private() {
    let studio = Studio::new();
    let id = studio.started().id;
    studio.advance(&id).unwrap();
    let id = studio.write(json!({ "stage": "saved", "job": "needle_job", "media": "needle_media", "file": "/none.png", "id": id.as_str() }));
    // The account is known for a minute, and the connection is gone.
    let closed = Server::closed();
    let mut config = AccountConfig::new(closed.url.as_str());
    config.clock = studio.clock.clone();
    let offline = ArtCraftAccount::new(config).unwrap().generator(&session(), &studio.records);
    let error = offline.make_private(&id, &CancelToken::new()).unwrap_err();
    assert_eq!(error.kind, ErrorKind::Network);
    assert_eq!(studio.records.job(&id).unwrap().unwrap().private, Privacy::NotYet);
    assert!(offline.pause_after(&id, &error).is_some());
}

#[test]
fn a_picture_of_another_host_is_not_asked_for() {
    for address in ["https://pictures.example/needle/file.png", "file:///needle/file.png", "not an address"] {
        let (studio, id) = Studio::finished(only(JOB, move || finished(address)));
        let done = studio.advance(&id).unwrap();
        assert_eq!((done.job.state, done.next), (NOT_DOWNLOADED, None), "{address}");
        assert_eq!(studio.asked(FILE), 0);
        assert!(studio.pictures().is_empty());
    }
}

#[test]
fn a_file_that_is_no_picture_or_too_large_is_not_saved() {
    let too_long = || Reply::Raw(format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n", 128 * 1024 * 1024 + 1).into_bytes());
    let files: [fn() -> Reply; 4] = [too_long, || file(&png(20_000, 20_000)), || file(b"<html>"), || status(404)];
    for (n, answer) in files.into_iter().enumerate() {
        let (studio, id) = Studio::finished(only(FILE, answer));
        assert_eq!(studio.advance(&id).unwrap().job.state, NOT_DOWNLOADED, "{n}");
        assert_eq!(studio.asked(FILE), 1, "{n}: another try gives the same");
        assert!(studio.pictures().is_empty(), "{n}");
        assert!(studio.again(&id, None).is_err(), "{n}");
    }
}

#[test]
fn a_download_is_tried_three_times_and_again_when_the_person_asks() {
    let (studio, id) = Studio::finished(only(FILE, || status(503)));
    let done = studio.advance(&id).unwrap();
    assert_eq!((done.job.state, done.job.private, done.next), (NOT_DOWNLOADED, Privacy::Private, None));
    assert_eq!(studio.asked(FILE), 3);
    studio.advance(&id).unwrap();
    assert_eq!(studio.asked(FILE), 3);
    assert_eq!(studio.restarted().unfinished().unwrap(), std::slice::from_ref(&id));

    studio.answer(|_| None);
    let saved = studio.again(&id, None).unwrap();
    assert!(matches!(saved.state, JobState::Ready { .. }));
    assert_eq!((studio.paid(), studio.asked(PRIVATE)), (1, 1));
}

#[test]
fn a_download_that_takes_too_long_ends() {
    let studio = Studio::with(|config| config.made_picture_timeout = Duration::from_millis(100));
    let id = studio.started().id;
    studio.always(FILE, || Reply::Held("begins".to_owned()));
    assert_eq!(studio.advance(&id).unwrap().job.state, NOT_DOWNLOADED);
    assert!(studio.pictures().is_empty());
}

#[test]
fn a_file_is_named_by_the_time_of_the_press_and_replaces_none() {
    let studio = Studio::new();
    let id = studio.started().id;
    studio.follow(&id);
    let first = studio.pictures().remove(0);
    let name = first.file_name().unwrap().to_str().unwrap();
    let digits: String = name.chars().map(|c| if c.is_ascii_digit() { '0' } else { c }).collect();
    assert_eq!(digits, "Picture 0000-00-00 00.00.00.png");
    assert!(first.parent().unwrap().file_name().unwrap().to_str().unwrap().starts_with("mira-"));

    std::fs::write(&first, "the person's own").unwrap();
    let JobState::Ready { file: second } = studio.again(&id, None).unwrap().state else { panic!("saved") };
    assert_eq!(second.file_name().unwrap().to_str().unwrap(), name.replace(".png", " 2.png"));
    assert_eq!(std::fs::read(first).unwrap(), b"the person's own");
}

#[test]
fn a_picture_can_be_downloaded_into_another_folder() {
    let studio = Studio::new();
    let id = studio.started().id;
    studio.follow(&id);
    std::fs::remove_file(studio.pictures().remove(0)).unwrap();
    assert!(matches!(studio.state(&id), JobState::FileMissing { .. }));

    let chosen = studio.folder.path().join("chosen");
    let JobState::Ready { file } = studio.again(&id, Some(&chosen)).unwrap().state else { panic!("saved") };
    assert_eq!(file.parent().unwrap(), chosen);
    assert_eq!(studio.state(&id), JobState::Ready { file });

    let blocked = studio.folder.path().join("blocked");
    std::fs::write(&blocked, "").unwrap();
    assert_eq!(studio.again(&id, Some(&blocked)).unwrap_err().kind, ErrorKind::Storage);
    assert!(matches!(studio.state(&id), JobState::Ready { .. }), "the saved one still counts");
}

#[test]
fn only_a_finished_picture_can_be_downloaded_again() {
    let studio = Studio::new();
    for stage in ["sending", "started", "refused", "failed"] {
        let id = studio.write(json!({ "stage": stage, "job": "needle_job" }));
        assert_eq!(studio.again(&id, None).unwrap_err().kind, ErrorKind::InvalidRequest, "{stage}");
    }
    assert_eq!(studio.server.count(), 0);
}

#[test]
fn a_finished_picture_has_a_page_on_the_website() {
    let studio = Studio::new();
    let job = studio.started();
    assert!(job.web_address().is_none());
    let page = studio.follow(&job.id).web_address().unwrap();
    assert_eq!(page.expose(), "https://app.getartcraft.com/media/needle_media");
}
