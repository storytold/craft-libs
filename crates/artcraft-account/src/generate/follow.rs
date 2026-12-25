//! Following a job from the answer to the saved picture. Every step here can be repeated.
use super::{
    Generator, Inner,
    disk::{Kept, NoLock},
    record::{Failure, Job, JobId, JobState, Privacy, Record, SaveProblem, Stage, token},
    records::unix,
};
use crate::{
    clock::CancelToken,
    error::{Error, ErrorKind},
    http::Fail,
};
use craft_suite_account::Secret;
use serde_json::Value;
use std::{
    path::{Path, PathBuf},
    sync::PoisonError,
    time::Duration,
};

/// How long to wait while another window works on the job.
const ELSEWHERE: Duration = Duration::from_secs(5);
/// Until this age of a job, how long to wait between two questions.
const PAUSES: [(u64, Duration); 2] = [(60, Duration::from_secs(2)), (600, Duration::from_secs(5))];
const LONGEST_PAUSE: Duration = Duration::from_secs(60);
/// The longest pause ArtCraft can ask for. A finished picture is neither private nor saved until then.
pub(super) const LONGEST_ASKED: Duration = Duration::from_secs(3600);
/// How often a finished job without a picture is asked about.
const EMPTY_ANSWERS: u32 = 5;
/// A job is given up when ArtCraft has not known it for this many seconds, and for this many questions.
const MISSING_FOR: i64 = 24 * 60 * 60;
const MISSING_ANSWERS: u32 = 3;

/// The failed tries that go on in a later call, since ArtCraft asked for a long pause or could not be
/// reached.
#[derive(Clone, Copy, Default)]
pub(super) struct Tries {
    pub failed: u32,
    /// When the next one may be sent. `None` when none waits.
    pub not_before: Option<Duration>,
}

/// What a [`Generator`] tried for one job.
#[derive(Clone, Default)]
pub(super) struct Run {
    /// When this generator asked for the first time.
    first: Option<Duration>,
    errors: u32,
    missing: u32,
    empty: u32,
    /// A job that was given up was asked about once more.
    asked_missing: bool,
    /// Marking private came to an end, and the record says how.
    pub marked: bool,
    /// Saving came to an end, and the record says how.
    pub saved: bool,
    pub mark: Tries,
    pub save: Tries,
    /// The picture that was written while its record could not be changed.
    pub file: Option<PathBuf>,
}

impl Run {
    /// Whether marking the finished picture private is left to do.
    fn has_to_mark(&self, record: &Record) -> bool {
        match record.private {
            Privacy::Private => false,
            Privacy::NotYet => true,
            Privacy::Failed => !self.marked,
        }
    }

    /// Whether saving the finished picture is left to do.
    fn has_to_save(&self, record: &Record) -> bool {
        record.stage == Stage::Finished && !self.saved
    }
}

/// Where a job is after one piece of work.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Advanced {
    pub job: Job,
    /// When to call again. `None` when nothing is left to do without the person.
    pub next: Option<Duration>,
}

impl Generator {
    /// Does the next piece of work for one job: asks how far it is, marks a finished picture private,
    /// and downloads and saves it. It can be called again at any time, also after a restart and while
    /// another window does the same.
    ///
    /// # Errors
    /// [`ErrorKind::Auth`] when the session has ended, [`ErrorKind::OtherAccount`] when it belongs to
    /// another account by now, [`ErrorKind::Gone`] and [`ErrorKind::Damaged`] when there is no usable
    /// record, and the errors of a request. The record keeps what was done before the error: a picture can
    /// be saved when marking it private gave one. [`Self::pause_after`] says when to call again. A
    /// download or a file that failed is no error but a [`JobState::Finished`] with the reason. When
    /// ArtCraft asks for a long pause before the next try to mark or to download it,
    /// [`Advanced::next`] has the pause, and the tries go on with the next call.
    pub fn advance(&self, id: &JobId, cancel: &CancelToken) -> Result<Advanced, Error> {
        let id = id.clone();
        self.run(cancel, move |inner, cancel| {
            let result = inner.advance(&id, cancel);
            inner.change_run(&id, |run| match &result {
                Ok(_) => run.errors = 0,
                Err(error) if error.may_pass() => run.errors = run.errors.saturating_add(1),
                Err(_) => {}
            });
            result
        })
    }

    /// How long to wait after an error of [`Self::advance`] before the next call. It gets longer with
    /// each error, up to a minute. When ArtCraft asked for a longer pause it is that one, up to an
    /// hour. `None` when another call gives the same error.
    pub fn pause_after(&self, id: &JobId, error: &Error) -> Option<Duration> {
        let errors = self.inner.run_of(id).errors.clamp(1, 6);
        let usual = Duration::from_secs(1 << errors).min(LONGEST_PAUSE);
        let asked = Duration::from_secs(error.retry_after_secs.unwrap_or(0)).min(LONGEST_ASKED);
        error.may_pass().then(|| usual.max(asked))
    }

    /// Calls [`Self::advance`] until nothing is left to do, and gives each change to `changed`. It waits
    /// between the calls and goes on after an error that may pass.
    ///
    /// # Errors
    /// [`ErrorKind::Cancelled`], and those of [`Self::advance`] that do not pass.
    pub fn follow(&self, id: &JobId, cancel: &CancelToken, changed: &mut dyn FnMut(&Job)) -> Result<Job, Error> {
        let mut last = None;
        loop {
            let result = self.advance(id, cancel);
            let (job, next) = match &result {
                Ok(advanced) => (Some(advanced.job.clone()), advanced.next),
                Err(error) => (self.inner.records.job(id).ok().flatten(), self.pause_after(id, error)),
            };
            if let Some(job) = job.filter(|job| last.as_ref() != Some(job)) {
                changed(&job);
                last = Some(job);
            }
            match (next, result) {
                (Some(pause), _) => self.inner.signed.core.clock.pause(pause, Some(cancel)),
                (None, result) => return result.map(|advanced| advanced.job),
            }
            cancel.check()?;
        }
    }

    /// The jobs with work left, newest first: those being made, not saved or not private, also when the
    /// row was removed, and those ArtCraft did not find. Uses no network. Call it when the app starts and
    /// after signing in, and [`Self::follow`] each one.
    ///
    /// While the system does not give the file of a record, it reads again for about half a second. A
    /// record that none of these tries could read is left out, and a later call can list it.
    ///
    /// # Errors
    /// [`ErrorKind::Storage`] when the folder cannot be read.
    pub fn unfinished(&self) -> Result<Vec<JobId>, Error> {
        let listed = self.inner.records.disk.every_record()?;
        Ok(listed.kept.into_iter().filter(|kept| kept.record.has_work()).map(|kept| kept.record.id).collect())
    }

    /// Downloads a finished picture again, into `folder` when one is given. It costs no credits.
    ///
    /// When ArtCraft had named no picture before, the job is asked again. It can come back without a
    /// file, and its state says why. When it comes back with [`Privacy::NotYet`], call [`Self::follow`]
    /// to go on with marking it private.
    ///
    /// # Errors
    /// Why there is no file: [`ErrorKind::Storage`] when it could not be written, and otherwise the errors
    /// of [`Self::advance`] and of a download. [`ErrorKind::InvalidRequest`] when the picture is not
    /// finished or another window works on it.
    pub fn download_again(&self, id: &JobId, folder: Option<&Path>, cancel: &CancelToken) -> Result<Job, Error> {
        let (id, folder) = (id.clone(), folder.map(Path::to_owned));
        self.run(cancel, move |inner, cancel| inner.download_again(&id, folder.as_deref(), cancel))
    }

    /// Tries again to mark a finished picture private. One that is private already sends nothing. After
    /// three refused tries the job has [`Privacy::Failed`].
    ///
    /// # Errors
    /// [`ErrorKind::InvalidRequest`] when the picture is not finished or another window works on it, and
    /// the errors of [`Self::advance`].
    pub fn make_private(&self, id: &JobId, cancel: &CancelToken) -> Result<Job, Error> {
        let id = id.clone();
        self.run(cancel, move |inner, cancel| {
            let _lock = inner.records.disk.lock_job_soon(&id)?;
            let record = inner.records.disk.known(&id)?.record;
            if record.media.is_none() {
                return Err(not_finished());
            }
            if record.private != Privacy::Private {
                inner.same_account()?;
                // When this ends with an error, the next `advance` goes on with the tries.
                inner.change_run(&id, |run| (run.mark, run.marked) = (Tries::default(), false));
                inner.mark(&id, cancel)?;
            }
            inner.job(&id)
        })
    }
}

fn not_finished() -> Error {
    Error::new(ErrorKind::InvalidRequest, "this picture is not finished")
}

impl Inner {
    pub(super) fn run_of(&self, id: &JobId) -> Run {
        self.runs.lock().unwrap_or_else(PoisonError::into_inner).get(id).cloned().unwrap_or_default()
    }

    /// Changes what is known about the tries, and returns it.
    pub(super) fn change_run(&self, id: &JobId, change: impl FnOnce(&mut Run)) -> Run {
        let mut runs = self.runs.lock().unwrap_or_else(PoisonError::into_inner);
        let run = runs.entry(id.clone()).or_default();
        change(run);
        run.clone()
    }

    /// The job for a caller that holds its lock.
    fn job(&self, id: &JobId) -> Result<Job, Error> {
        let disk = &self.records.disk;
        Ok(disk.job_when(&disk.known(id)?, false))
    }

    fn is_done(&self, record: &Record) -> bool {
        let run = self.run_of(&record.id);
        let marked = !run.has_to_mark(record);
        match record.stage {
            Stage::Sending | Stage::Refused | Stage::NewTry => true,
            Stage::Started => run.empty >= EMPTY_ANSWERS,
            Stage::Finished => marked && run.saved,
            Stage::Saved => marked,
            Stage::Failed => record.missing_since.is_none() || run.asked_missing,
        }
    }

    fn advance(&self, id: &JobId, cancel: &CancelToken) -> Result<Advanced, Error> {
        let disk = &self.records.disk;
        disk.write_newer();
        let elsewhere = |kept: &Kept| Advanced { job: disk.job(kept), next: Some(ELSEWHERE) };
        let kept = disk.known(id)?;
        if self.is_done(&kept.record) {
            let job = disk.job(&kept);
            let next = (job.state == JobState::Sending).then_some(ELSEWHERE);
            return Ok(Advanced { job, next });
        }
        let _lock = match disk.lock_job(id) {
            Ok(lock) => lock,
            Err(NoLock::Held) => return Ok(elsewhere(&kept)),
            Err(NoLock::Failed(error)) => return Err(error),
        };
        // Another window may have done it until now.
        let record = disk.known(id)?.record;
        let next = if self.is_done(&record) {
            None
        } else {
            self.same_account()?;
            match record.stage {
                Stage::Started | Stage::Failed => self.ask(&record, None, cancel)?,
                _ => self.finish(id, None, None, cancel)?,
            }
        };
        Ok(Advanced { job: self.job(id)?, next })
    }

    fn download_again(&self, id: &JobId, folder: Option<&Path>, cancel: &CancelToken) -> Result<Job, Error> {
        let disk = &self.records.disk;
        let _lock = disk.lock_job_soon(id)?;
        let record = disk.known(id)?.record;
        let before = self.run_of(id);
        self.change_run(id, |run| run.save = Tries::default());
        match record.stage {
            // ArtCraft said that it is finished and named no picture.
            Stage::Started if record.save_problem.is_some() => {
                self.same_account()?;
                self.change_run(id, |run| (run.empty, run.saved) = (0, false));
                self.ask(&record, folder, cancel)?;
            }
            Stage::Finished | Stage::Saved => {
                let saved = self.same_account().and_then(|()| self.save(id, None, folder, true, cancel));
                if !matches!(saved, Ok(None)) && !before.saved && before.save.not_before.is_some() {
                    // The tries that wait for their time go on without this call.
                    self.change_run(id, |run| {
                        let not_before = before.save.not_before.max(run.save.not_before);
                        (run.saved, run.save) = (false, Tries { not_before, ..before.save });
                    });
                }
                if let Some(failed) = saved? {
                    return Err(failed.error);
                }
            }
            _ => return Err(not_finished()),
        }
        self.job(id)
    }

    /// Asks how far a started job is.
    fn ask(&self, record: &Record, folder: Option<&Path>, cancel: &CancelToken) -> Result<Option<Duration>, Error> {
        let (id, disk) = (&record.id, &self.records.disk);
        let now = self.signed.core.clock.now();
        self.change_run(id, |run| run.first = run.first.or(Some(now)));
        let body = match self.job_answer(record) {
            Ok(body) => body,
            Err(fail) if fail.status == Some(404) => return self.not_found(record),
            Err(fail) => {
                if fail.status.is_some() && record.stage == Stage::Started && record.missing_since.is_some() {
                    disk.change(id, |record| {
                        record.missing_since = None;
                        Ok(())
                    })?;
                }
                return Err(fail.error);
            }
        };
        cancel.check()?;
        let text = |path: &str| body.pointer(path).and_then(Value::as_str);
        let status = text("/state/status/status").ok_or_else(|| Fail::unexpected().error)?;
        match status {
            "complete_success" => {
                let is_file = text("/state/maybe_result/entity_type") == Some("media_file");
                let media = token(body.pointer("/state/maybe_result/entity_token")).filter(|_| is_file);
                let Some(media) = media else {
                    return self.no_picture(record);
                };
                disk.change(id, |record| {
                    (record.stage, record.media) = (Stage::Finished, Some(media));
                    (record.failure, record.save_problem, record.missing_since) = (None, None, None);
                    Ok(())
                })?;
                disk.set_percent(id, None);
                self.finish(id, address(&body), folder, cancel)
            }
            "complete_failure" | "dead" | "cancelled_by_user" | "cancelled_by_system" => {
                let category = text("/state/status/maybe_failure_category").unwrap_or_default();
                let rules = category == "model_rules_violation" || category.starts_with("rule_bans_");
                disk.change(id, |record| {
                    (record.stage, record.failure) = (Stage::Failed, Some(if rules { Failure::Rules } else { Failure::Other }));
                    (record.save_problem, record.missing_since) = (None, None);
                    Ok(())
                })?;
                disk.set_percent(id, None);
                Ok(None)
            }
            _ => {
                let percent = body.pointer("/state/status/progress_percentage").and_then(Value::as_u64);
                disk.set_percent(id, percent.and_then(|percent| u8::try_from(percent.min(100)).ok()));
                self.goes_on(id, |record| record.save_problem = None)?;
                Ok(Some(self.pause(record)))
            }
        }
    }

    pub(super) fn job_answer(&self, record: &Record) -> Result<Value, Fail> {
        let job = record.job.as_deref().ok_or_else(Fail::unexpected)?;
        self.get(&format!("/v1/jobs/job/{job}")).map(|reply| reply.body)
    }

    /// ArtCraft knows the job, so it is on again, also after it was given up.
    fn goes_on(&self, id: &JobId, change: impl FnOnce(&mut Record)) -> Result<Kept, Error> {
        self.records.disk.change(id, |record| {
            (record.stage, record.failure, record.missing_since) = (Stage::Started, None, None);
            change(record);
            Ok(())
        })
    }

    /// Finished, and without a picture. That happens when the session is not the one of the job.
    fn no_picture(&self, record: &Record) -> Result<Option<Duration>, Error> {
        self.is_ours(&self.signed.check()?)?;
        let empty = self.run_of(&record.id).empty.saturating_add(1);
        let given_up = empty >= EMPTY_ANSWERS;
        self.goes_on(&record.id, |record| {
            if given_up {
                record.save_problem = Some(SaveProblem::Download);
            }
        })?;
        // The last answer counts once the record says so. Otherwise nobody would ask again.
        self.change_run(&record.id, |run| run.empty = empty);
        Ok((!given_up).then(|| self.pause(record)))
    }

    /// ArtCraft does not know the job. That says nothing about the credits, so it is asked for a day.
    fn not_found(&self, record: &Record) -> Result<Option<Duration>, Error> {
        let now = unix(self.signed.core.clock.date());
        let since = record.missing_since.unwrap_or(now).min(now);
        let run = self.change_run(&record.id, |run| run.missing = run.missing.saturating_add(1));
        let given_up = record.stage == Stage::Failed || (now - since >= MISSING_FOR && run.missing >= MISSING_ANSWERS);
        self.records.disk.change(&record.id, |record| {
            record.missing_since = Some(since);
            if given_up {
                (record.stage, record.failure) = (Stage::Failed, Some(Failure::Other));
            }
            Ok(())
        })?;
        if given_up {
            self.change_run(&record.id, |run| run.asked_missing = true);
        }
        Ok((!given_up).then(|| self.pause(record)))
    }

    /// Marks a finished picture private, then saves it. One goes on when the other fails, or when
    /// ArtCraft asked for a long pause before the other.
    fn finish(&self, id: &JobId, address: Option<Secret>, folder: Option<&Path>, cancel: &CancelToken) -> Result<Option<Duration>, Error> {
        let record = self.records.disk.known(id)?.record;
        let run = self.run_of(id);
        let clock = &self.signed.core.clock;
        let rest = |tries: Tries| Some(tries.not_before?.saturating_sub(clock.now()));
        let may_go_on = |tries: Tries| rest(tries).is_none_or(|rest| rest.is_zero());
        let marked = if run.has_to_mark(&record) && may_go_on(run.mark) { self.mark(id, cancel) } else { Ok(()) };
        cancel.check()?;
        // A picture that was written already needs no download.
        if run.has_to_save(&record) && (run.file.is_some() || may_go_on(run.save)) {
            self.save(id, address, folder, false, cancel)?;
        }
        // Another window can have done the one that waits.
        let (record, run) = (self.records.disk.known(id)?.record, self.run_of(id));
        let mark_rest = rest(run.mark).filter(|_| run.has_to_mark(&record));
        let save_rest = rest(run.save).filter(|_| run.has_to_save(&record));
        // An asked pause is no error here. The next call comes when the first of the two may go on.
        marked.or_else(|error| if mark_rest.is_some() { Ok(()) } else { Err(error) })?;
        Ok(mark_rest.into_iter().chain(save_rest).min())
    }

    /// The pause until the next question, by the age of the job.
    fn pause(&self, record: &Record) -> Duration {
        let clock = &self.signed.core.clock;
        let by_date = u64::try_from(unix(clock.date()).saturating_sub(record.pressed_at)).unwrap_or(0);
        let followed = self.run_of(&record.id).first.map_or(0, |first| clock.now().saturating_sub(first).as_secs());
        let age = by_date.max(followed);
        PAUSES.iter().find(|(until, _)| age < *until).map_or(LONGEST_PAUSE, |(_, pause)| *pause)
    }
}

/// Where the picture of a finished job is.
pub(super) fn address(body: &Value) -> Option<Secret> {
    body.pointer("/state/maybe_result/media_links/cdn_url").and_then(Value::as_str).map(Secret::new)
}
