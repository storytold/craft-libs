//! The client with the stand-in runner, over the real local transport.

use std::sync::{Arc, mpsc};
use std::time::Duration;

use craft_ipc::wire::{MAX_CONNECTIONS, MAX_PICTURES};
use craft_runner::protocol::{Click, JobSupport, JobType, Missing, Origin, Prompt, PromptError, ProtocolRange, method};
use craft_runner::testing::{MODEL, StandInRunner};
use serde_json::json;

use craft_runner::{Availability, Job, JobStatus, PictureHandle, Program, Runner, RunnerError, RunnerOptions, Segmented};

/// Only a run that fails waits this long.
const HANG: Duration = Duration::from_secs(60);

const RED: [u8; 4] = [255, 0, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];
const CLEAR: [u8; 4] = [0; 4];

fn end<T>(job: &Job<T>) -> Result<T, RunnerError> {
    job.wait(HANG).expect("the job did not end")
}

/// Options that find `runner` and no installed program.
fn options(runner: &StandInRunner) -> RunnerOptions {
    let mut options = runner.options();
    options.program = Some(Program { path: "/no/such/program".into(), ..Program::default() });
    options
}

/// 4 by 2 pixels: red, red, blue, clear in both rows, and 3 bytes after each row.
fn picture(runner: &Runner) -> PictureHandle {
    let row = [RED, RED, BLUE, CLEAR].concat();
    runner.picture(4, 2, 19, [&row[..], &[9; 3], &row[..], &[9; 3]].concat()).unwrap()
}

fn red_click(runner: &Runner, picture: &PictureHandle) -> Job<Segmented> {
    runner.segment(picture, Prompt::Clicks(vec![Click::include(0.5, 0.5)]))
}

fn count(runner: &StandInRunner, method: &str) -> usize {
    runner.calls().iter().filter(|call| *call == method).count()
}

#[test]
fn debug_shows_environment_names_without_values() {
    let program = Program { env: vec![("EXAMPLE_NAME".into(), "example-value".into())], ..Program::default() };
    let mut options = RunnerOptions::new("test-app", "1");
    let program_debug = format!("{program:?}");
    options.program = Some(program);
    for debug in [program_debug, format!("{options:?}")] {
        assert!(debug.contains("EXAMPLE_NAME"));
        assert!(!debug.contains("example-value"));
    }
}

#[test]
fn a_whole_job_gives_a_mask_and_the_next_one_uses_the_same_picture() {
    let stand_in = StandInRunner::start().unwrap();
    stand_in.set_origin(Origin::online("Example Service"));
    let mut options = options(&stand_in);
    let (changed, changes) = mpsc::channel();
    options.on_change = Some(Arc::new(move || {
        let _ = changed.send(());
    }));
    let runner = Runner::new(options);
    let picture = picture(&runner);

    let job = red_click(&runner, &picture);
    let segmented = end(&job).unwrap();
    assert_eq!((segmented.mask.w(), segmented.mask.h()), (4, 2));
    assert_eq!(segmented.mask.pixels(), [255, 255, 0, 0, 255, 255, 0, 0]);
    assert_eq!(segmented.origin, Origin::online("Example Service"));
    assert_eq!(job.status(), JobStatus::Done);
    assert!(job.take().is_none(), "the outcome is given once");
    changes.recv_timeout(HANG).expect("the app is told about the change");

    let words = end(&runner.segment(&picture, Prompt::Description("anything".into()))).unwrap();
    assert_eq!(words.mask.pixels(), [255, 255, 255, 0, 255, 255, 255, 0]);
    let nothing = Prompt::Clicks(vec![Click::include(4.0, 2.0), Click::exclude(3.5, 0.5)]);
    assert!(end(&runner.segment(&picture, nothing)).unwrap().mask.pixels().iter().all(|value| *value == 0));
    assert_eq!(count(&stand_in, "picture"), 1, "the picture is sent once");

    drop(picture);
    assert!(stand_in.wait_for_call("picture.close", 1));
    assert_eq!(stand_in.kept(), (0, 0), "nothing of the picture stays with the runner");
}

#[test]
fn a_job_canceled_before_it_starts_never_reaches_the_runner() {
    let stand_in = StandInRunner::start().unwrap();
    let runner = Runner::new(options(&stand_in));
    let picture = picture(&runner);
    // The first request waits for its answer, so the job behind it cannot start.
    stand_in.pause();
    let look = runner.look();
    assert!(stand_in.wait_for_call(method::CAPABILITIES, 1));
    let job = red_click(&runner, &picture);
    let removal = runner.remove_model(MODEL);
    removal.cancel();
    assert_eq!(job.status(), JobStatus::Waiting);
    job.cancel();
    assert_eq!(job.status(), JobStatus::Canceled, "the app does not wait for the runner");
    assert_eq!(job.take(), Some(Err(RunnerError::Canceled)));
    stand_in.resume();
    assert!(matches!(end(&look), Ok(Availability::Ready(_))));
    // Commands are done in order, so the canceled one is over when this one is.
    end(&runner.models()).unwrap();
    assert_eq!((count(&stand_in, "picture"), count(&stand_in, method::JOB_START)), (0, 0));
    assert_eq!(count(&stand_in, method::MODEL_REMOVE), 0);

    // Canceled while the runner is asked what it can do.
    stand_in.pause();
    let asked = count(&stand_in, method::CAPABILITIES);
    let removal = runner.remove_model(MODEL);
    assert!(stand_in.wait_for_call(method::CAPABILITIES, asked + 1));
    removal.cancel();
    stand_in.resume();
    end(&runner.models()).unwrap();
    assert_eq!(count(&stand_in, method::MODEL_REMOVE), 0);
}

#[test]
fn a_running_job_shows_its_progress_and_can_be_canceled_or_dropped() {
    let stand_in = StandInRunner::start().unwrap();
    stand_in.hold(Some(0.25));
    let runner = Runner::new(options(&stand_in));
    let picture = picture(&runner);
    let (first, second) = (red_click(&runner, &picture), red_click(&runner, &picture));
    // Each job was asked at least twice, so the first answer has been used.
    assert!(stand_in.wait_for_call(method::JOB_PROGRESS, 5));
    assert_eq!(first.status(), JobStatus::Running(Some(0.25)));
    first.cancel();
    assert_eq!(end(&first), Err(RunnerError::Canceled));
    assert!(stand_in.wait_for_call(method::JOB_CANCEL, 1));
    assert_eq!(stand_in.kept(), (1, 1), "the other job and the picture stay");
    drop(second);
    assert!(stand_in.wait_for_call(method::JOB_CANCEL, 2));
    assert_eq!(stand_in.kept(), (1, 0));
}

#[test]
fn progress_can_return_to_waiting_and_then_cancel_the_job() {
    let stand_in = StandInRunner::start().unwrap();
    stand_in.hold(None);
    let runner = Runner::new(options(&stand_in));
    let picture = picture(&runner);
    let job = red_click(&runner, &picture);
    assert!(stand_in.wait_for_call(method::JOB_PROGRESS, 2));
    assert_eq!(job.status(), JobStatus::Running(None));

    stand_in.set_answer(method::JOB_PROGRESS, Some(json!({"state": "waiting"})));
    let asked = count(&stand_in, method::JOB_PROGRESS);
    assert!(stand_in.wait_for_call(method::JOB_PROGRESS, asked + 2));
    assert_eq!(job.status(), JobStatus::Waiting);

    stand_in.set_answer(method::JOB_PROGRESS, Some(json!({"state": "canceled"})));
    assert_eq!(end(&job), Err(RunnerError::Canceled));
    end(&runner.models()).unwrap();
    assert_eq!(stand_in.kept(), (1, 0));
}

#[test]
fn a_runner_that_stops_ends_its_jobs_and_the_next_job_uses_the_next_runner() {
    let stand_in = StandInRunner::start().unwrap();
    stand_in.hold(None);
    let options = options(&stand_in);
    let folder = options.runtime.clone().unwrap();
    let runner = Runner::new(options);
    let picture = picture(&runner);
    let job = red_click(&runner, &picture);
    assert!(stand_in.wait_for_call(method::JOB_PROGRESS, 1));
    stand_in.stop();
    assert_eq!(end(&job), Err(RunnerError::Lost));
    assert_eq!(job.status(), JobStatus::Failed);
    assert_eq!(end(&runner.look()), Ok(Availability::NotInstalled));

    let next = StandInRunner::start_in(folder.path(), "stand-in-next").unwrap();
    end(&red_click(&runner, &picture)).unwrap();
    assert_eq!(count(&next, "picture"), 1, "the new runner gets the picture");
}

#[test]
fn a_computer_without_a_runner_is_an_ordinary_state() {
    let stand_in = StandInRunner::start().unwrap();
    stand_in.stop();
    let mut options = options(&stand_in);
    options.start_on_demand = true;
    let runner = Runner::new(options.clone());
    for job in [runner.look(), runner.start()] {
        assert_eq!(end(&job), Ok(Availability::NotInstalled));
        assert_eq!(job.status(), JobStatus::Done);
    }
    assert_eq!(end(&red_click(&runner, &picture(&runner))), Err(RunnerError::NotInstalled));

    // Installed, and the app does not start it.
    options.start_on_demand = false;
    options.program = Some(Program { path: std::env::current_exe().unwrap(), ..Program::default() });
    let runner = Runner::new(options);
    assert_eq!(end(&runner.look()), Ok(Availability::NotRunning));
    assert_eq!(end(&runner.models()), Err(RunnerError::NotRunning));
}

#[test]
fn an_older_and_a_newer_runner_are_told_apart() {
    let range = |min, max| ProtocolRange { min, max };
    let stand_in = StandInRunner::start().unwrap();
    let runner = Runner::new(options(&stand_in));
    stand_in.set_protocol(range(0, 0));
    assert_eq!(end(&runner.look()), Ok(Availability::TooOld(range(0, 0))));
    stand_in.set_protocol(range(2, 3));
    assert_eq!(end(&runner.look()), Ok(Availability::TooNew(range(2, 3))));
    assert_eq!(end(&red_click(&runner, &picture(&runner))), Err(RunnerError::TooNew(range(2, 3))));
    // A newer runner that still speaks version 1.
    stand_in.set_protocol(range(1, 3));
    assert!(matches!(end(&runner.look()), Ok(Availability::Ready(found)) if found.protocol == 1));
}

#[test]
fn a_capabilities_reply_can_report_a_protocol_that_is_too_new() {
    let stand_in = StandInRunner::start().unwrap();
    stand_in.set_answer(method::CAPABILITIES, Some(json!({"protocol": 9, "jobs": []})));
    let runner = Runner::new(options(&stand_in));
    let range = ProtocolRange { min: 9, max: 9 };
    assert_eq!(end(&runner.look()), Ok(Availability::TooNew(range)));
    assert_eq!(end(&runner.models()), Err(RunnerError::TooNew(range)));
}

#[test]
fn model_removal_requires_an_object_reply() {
    let stand_in = StandInRunner::start().unwrap();
    let runner = Runner::new(options(&stand_in));
    for reply in [json!(null), json!(true), json!("removed"), json!([])] {
        stand_in.set_answer(method::MODEL_REMOVE, Some(reply));
        assert!(matches!(end(&runner.remove_model(MODEL)), Err(RunnerError::Answer(_))));
    }
    stand_in.set_answer(method::MODEL_REMOVE, None);
    assert_eq!(end(&runner.remove_model(MODEL)), Ok(()));
}

#[test]
fn a_segment_result_requires_a_model_or_service_before_fetching_the_mask() {
    let stand_in = StandInRunner::start().unwrap();
    let runner = Runner::new(options(&stand_in));
    let picture = picture(&runner);
    for origin in [json!({"left_computer": false}), json!({"model": "", "service": "", "left_computer": true})] {
        stand_in.set_answer(method::JOB_RESULT, Some(json!({"origin": origin, "output": {"job": "segment", "w": 4, "h": 2}})));
        assert!(matches!(end(&red_click(&runner, &picture)), Err(RunnerError::Answer(_))));
    }
    assert_eq!(count(&stand_in, "mask"), 0);
}

#[test]
fn a_runner_with_other_jobs_or_without_its_model_says_so() {
    let stand_in = StandInRunner::start().unwrap();
    let runner = Runner::new(options(&stand_in));
    let picture = picture(&runner);
    stand_in.set_jobs(vec![JobSupport::ready(JobType::Other("upscale".into())), JobSupport::ready(JobType::Segment)]);
    end(&red_click(&runner, &picture)).expect("an unknown job type does not disturb the known one");
    stand_in.set_jobs(vec![JobSupport::ready(JobType::Other("upscale".into()))]);
    assert_eq!(end(&red_click(&runner, &picture)), Err(RunnerError::NotOffered(JobType::Segment)));

    stand_in.set_jobs(vec![JobSupport::ready(JobType::Segment)]);
    end(&runner.remove_model(MODEL)).unwrap();
    let missing = vec![Missing::model(MODEL)];
    assert_eq!(end(&red_click(&runner, &picture)), Err(RunnerError::NotReady { job: JobType::Segment, missing }));
    end(&runner.install_model(MODEL)).unwrap();
    assert!(end(&runner.models()).unwrap()[0].installed);
    end(&red_click(&runner, &picture)).unwrap();
    assert!(matches!(end(&runner.install_model("other")), Err(RunnerError::Refused { code, .. }) if code == "bad_params"));
}

#[test]
fn a_job_that_fails_leaves_the_connection_usable() {
    let stand_in = StandInRunner::start().unwrap();
    let runner = Runner::new(options(&stand_in));
    let picture = picture(&runner);
    stand_in.refuse_pictures(true);
    assert!(matches!(end(&red_click(&runner, &picture)), Err(RunnerError::Refused { .. })));
    stand_in.refuse_pictures(false);
    stand_in.set_failure(Some("no memory".into()));
    assert_eq!(end(&red_click(&runner, &picture)), Err(RunnerError::Failed("no memory".into())));
    stand_in.set_failure(None);
    end(&red_click(&runner, &picture)).unwrap();

    // An answer that is not a progress report fails the job, and the runner does not keep it.
    stand_in.set_answer(method::JOB_PROGRESS, Some(json!({"state": "asleep"})));
    assert!(matches!(end(&red_click(&runner, &picture)), Err(RunnerError::Answer(_))));
    stand_in.set_answer(method::JOB_PROGRESS, None);
    end(&runner.models()).unwrap();
    assert_eq!(stand_in.kept(), (1, 0));

    // A mask of another size than the picture is refused before its pixels are asked for.
    let wide = json!({"origin": Origin::local("x"), "output": {"job": "segment", "w": 5, "h": 2}});
    stand_in.set_answer(method::JOB_RESULT, Some(wide));
    let asked = count(&stand_in, "mask");
    assert!(matches!(end(&red_click(&runner, &picture)), Err(RunnerError::Answer(_))));
    assert_eq!(count(&stand_in, "mask"), asked);
    stand_in.set_answer(method::JOB_RESULT, None);
    end(&runner.models()).unwrap();
    assert_eq!(stand_in.kept(), (1, 0));

    // The stand-in gives no result of a job that goes on or failed, whatever a progress report says.
    stand_in.set_answer(method::JOB_PROGRESS, Some(json!({"state": "done"})));
    stand_in.hold(None);
    assert!(matches!(end(&red_click(&runner, &picture)), Err(RunnerError::Refused { .. })));
    stand_in.release();
    stand_in.set_failure(Some("no memory".into()));
    assert!(matches!(end(&red_click(&runner, &picture)), Err(RunnerError::Refused { .. })));
    stand_in.set_failure(None);
    stand_in.set_answer(method::JOB_PROGRESS, None);

    let outside = Prompt::Clicks(vec![Click::include(5.0, 0.0)]);
    assert_eq!(end(&runner.segment(&picture, outside)), Err(RunnerError::Prompt(PromptError::OutsidePicture)));
    assert!(matches!(runner.picture(4, 2, 16, vec![0; 31]), Err(RunnerError::Picture(_))));
    let other = Runner::new(options(&stand_in));
    assert!(matches!(end(&red_click(&other, &picture)), Err(RunnerError::Picture(_))));
}

#[test]
fn the_callback_does_not_run_on_the_thread_of_the_app() {
    let stand_in = StandInRunner::start().unwrap();
    stand_in.hold(None);
    let mut options = options(&stand_in);
    let (called, calls) = mpsc::channel();
    options.on_change = Some(Arc::new(move || {
        let _ = called.send(std::thread::current().id());
    }));
    let runner = Runner::new(options);
    let picture = picture(&runner);
    let job = red_click(&runner, &picture);
    let worker = calls.recv_timeout(HANG).expect("the job runs");
    assert_ne!(worker, std::thread::current().id());
    job.cancel();
    assert!(end(&runner.segment(&picture, Prompt::Clicks(vec![]))).is_err());
    end(&runner.models()).unwrap();
    assert!(calls.recv_timeout(HANG).is_ok(), "the list of models");
    assert!(calls.try_iter().all(|thread| thread == worker));
}

#[test]
fn an_installation_goes_on_without_its_job_and_ends_when_it_is_canceled() {
    let stand_in = StandInRunner::start().unwrap();
    let runner = Runner::new(options(&stand_in));
    end(&runner.remove_model(MODEL)).unwrap();
    stand_in.hold(None);
    let canceled = runner.install_model(MODEL);
    assert!(stand_in.wait_for_call(method::JOB_PROGRESS, 1));
    canceled.cancel();
    assert!(stand_in.wait_for_call(method::JOB_CANCEL, 1));
    stand_in.release();
    assert!(!end(&runner.models()).unwrap()[0].installed);

    stand_in.hold(None);
    drop(runner.install_model(MODEL));
    // The list comes after the start of the installation.
    assert!(!end(&runner.models()).unwrap()[0].installed);
    stand_in.release();
    assert!(end(&runner.models()).unwrap()[0].installed);
}

#[test]
fn a_callback_that_panics_ends_the_jobs_and_not_the_app() {
    fn broken() {
        panic!("the callback of the app");
    }
    let stand_in = StandInRunner::start().unwrap();
    stand_in.hold(None);
    let mut options = options(&stand_in);
    options.on_change = Some(Arc::new(broken));
    let runner = Runner::new(options);
    let picture = picture(&runner);
    let job = red_click(&runner, &picture);
    assert_eq!(end(&job), Err(RunnerError::Lost));
    assert_eq!(end(&red_click(&runner, &picture)), Err(RunnerError::Lost));
}

#[test]
fn a_share_outside_its_range_is_not_shown() {
    let stand_in = StandInRunner::start().unwrap();
    let runner = Runner::new(options(&stand_in));
    let picture = picture(&runner);
    for share in [-0.5, 1.5] {
        stand_in.hold(Some(share));
        let asked = count(&stand_in, method::JOB_PROGRESS);
        let job = red_click(&runner, &picture);
        // The job was asked twice, so the first answer has been used.
        assert!(stand_in.wait_for_call(method::JOB_PROGRESS, asked + 2));
        assert_eq!(job.status(), JobStatus::Running(None), "{share}");
        stand_in.release();
        end(&job).unwrap();
    }
}

#[test]
fn a_job_with_a_picture_too_many_is_refused_and_the_others_go_on() {
    let stand_in = StandInRunner::start().unwrap();
    stand_in.hold(None);
    let runner = Runner::new(options(&stand_in));
    let pictures: Vec<_> = (0..=MAX_PICTURES).map(|_| picture(&runner)).collect();
    let mut jobs: Vec<_> = pictures[..MAX_PICTURES].iter().map(|picture| red_click(&runner, picture)).collect();
    let refused = end(&red_click(&runner, &pictures[MAX_PICTURES]));
    assert!(matches!(&refused, Err(RunnerError::Refused { code, .. }) if code == "busy"), "{refused:?}");
    assert_eq!(stand_in.kept(), (MAX_PICTURES, MAX_PICTURES));
    drop(jobs.remove(0));
    assert!(stand_in.wait_for_call(method::JOB_CANCEL, 1));
    let next = red_click(&runner, &pictures[MAX_PICTURES]);
    stand_in.release();
    end(&next).unwrap();
    for job in &jobs {
        end(job).unwrap();
    }
}

/// Each picture and each mask has a connection of its own, which gives its place back when it closes.
#[test]
fn more_jobs_than_the_runner_has_connections_end_one_after_another() {
    let stand_in = StandInRunner::start().unwrap();
    let runner = Runner::new(options(&stand_in));
    for number in 0..=MAX_CONNECTIONS {
        end(&red_click(&runner, &picture(&runner))).unwrap_or_else(|err| panic!("job {number}: {err}"));
    }
    assert_eq!(["picture", "mask"].map(|transfer| count(&stand_in, transfer)), [MAX_CONNECTIONS + 1; 2]);
}

#[test]
fn the_runner_keeps_only_the_pictures_that_were_used_last() {
    let stand_in = StandInRunner::start().unwrap();
    let runner = Runner::new(options(&stand_in));
    let pictures: Vec<_> = (0..6).map(|_| picture(&runner)).collect();
    for picture in &pictures {
        end(&red_click(&runner, picture)).unwrap();
    }
    assert!(stand_in.kept().0 < pictures.len());
    let sent = count(&stand_in, "picture");
    end(&red_click(&runner, &pictures[5])).unwrap();
    assert_eq!(count(&stand_in, "picture"), sent, "the last picture is still there");
    end(&red_click(&runner, &pictures[0])).unwrap();
    assert_eq!(count(&stand_in, "picture"), sent + 1, "the first one is sent again");
}
