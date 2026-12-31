//! The thread that talks to the runner. One control connection stays open while it is used, and each
//! transfer of pixels has a short connection of its own.

use std::path::PathBuf;
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use craft_ipc::client::{Client, HelloClient};
use craft_ipc::picture::{PICTURES_CAP, PictureClient, PictureFormat, PictureLayout};
use craft_ipc::{Discovery, InstanceRecord, LinkError, RuntimeDir, launch, wire};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value, json};

use crate::client::{Availability, HeldPicture, Mask, PROGRAM, Program, RunnerOptions, Segmented};
use crate::error::RunnerError;
use crate::job::{JobStatus, Promise};
use crate::protocol::{
    Capabilities, CapabilitiesRequest, JobOutput, JobProgress, JobRef, JobRequest, JobResult, JobState, JobType, ModelInfo, ModelList, ModelRef,
    Prompt, ProtocolRange, RUNNER_CAP, SegmentRequest, method,
};

/// How many pictures stay with the runner between jobs. A server refuses more than
/// [`wire::MAX_PICTURES`].
const KEPT_PICTURES: usize = 4;
const _: () = assert!(KEPT_PICTURES < wire::MAX_PICTURES);

/// The longest wait for each answer about an installation that was canceled without a connection. The requests of the
/// app wait behind it.
const CANCEL_TIMEOUT: Duration = Duration::from_secs(2);

/// The time between two tries to cancel such an installation, besides the one of each request of the app.
const CANCEL_RETRY: Duration = Duration::from_secs(10);

pub(crate) enum Command {
    Look {
        start: bool,
        promise: Promise<Availability>,
    },
    Segment {
        picture: Arc<HeldPicture>,
        prompt: Prompt,
        promise: Promise<Segmented>,
    },
    Models(Promise<Vec<ModelInfo>>),
    Install {
        model: String,
        promise: Promise<()>,
    },
    Remove {
        model: String,
        promise: Promise<()>,
    },
    /// Nothing uses the picture with this id any more.
    Forget(u64),
}

struct Session {
    /// Counts up, so a job of an earlier connection is not taken for one of this connection.
    number: u64,
    client: Client,
    record: InstanceRecord,
    /// The pictures that the runner has, by id, the one used last at the end.
    pictures: Vec<(u64, String)>,
}

/// A job that the runner has.
struct Active {
    session: u64,
    /// The runner that has it.
    runner: InstanceRecord,
    id: JobRef,
    work: Work,
}

enum Work {
    Segment { picture: Arc<HeldPicture>, ticket: String, promise: Promise<Segmented> },
    Install(Promise<()>),
}

impl Work {
    fn is_canceled(&self) -> bool {
        match self {
            Self::Segment { promise, .. } => promise.is_canceled(),
            Self::Install(promise) => promise.is_canceled(),
        }
    }

    fn progress(&self, status: JobStatus) {
        match self {
            Self::Segment { promise, .. } => promise.progress(status),
            Self::Install(promise) => promise.progress(status),
        }
    }

    fn fail(self, err: RunnerError) {
        match self {
            Self::Segment { promise, .. } => promise.finish(Err(err)),
            Self::Install(promise) => promise.finish(Err(err)),
        }
    }
}

/// The records of the programs that run now.
fn scan(runtime: &RuntimeDir) -> Result<Vec<InstanceRecord>, RunnerError> {
    Discovery::scan(runtime).map_err(|err| RunnerError::Start(err.to_string()))
}

/// Whether a running program does jobs for the apps and takes the pictures for them.
fn is_runner(record: &InstanceRecord) -> bool {
    [RUNNER_CAP, PICTURES_CAP].iter().all(|wanted| record.caps().iter().any(|cap| cap == wanted))
}

pub(crate) struct Worker {
    options: RunnerOptions,
    commands: mpsc::Receiver<Command>,
    session: Option<Session>,
    sessions: u64,
    active: Vec<Active>,
    /// Canceled installations whose runner has not heard of it, since the connection was lost. They go on there without
    /// a connection.
    unheard: Vec<(InstanceRecord, JobRef)>,
    /// When their runners were last told, `None` when one of them still has to be told at once.
    canceled_at: Option<Instant>,
    /// The longest wait between two tries to tell them: [`CANCEL_RETRY`].
    cancel_retry: Duration,
}

impl Worker {
    pub(crate) fn new(mut options: RunnerOptions, commands: mpsc::Receiver<Command>) -> Self {
        options.progress_interval = options.progress_interval.max(Duration::from_millis(1));
        let (active, unheard) = (Vec::new(), Vec::new());
        Self { options, commands, session: None, sessions: 0, active, unheard, canceled_at: None, cancel_retry: CANCEL_RETRY }
    }

    /// Work until the app has dropped its [`crate::Runner`] and its pictures, no job is left, and each canceled
    /// installation has ended or its runner has heard of it.
    pub(crate) fn run(mut self) {
        loop {
            if let Some(wait) = self.wait_from(Instant::now()) {
                match self.commands.recv_timeout(wait) {
                    Ok(command) => self.handle(command),
                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                    Err(mpsc::RecvTimeoutError::Disconnected) => std::thread::sleep(wait),
                }
            } else {
                let Ok(command) = self.commands.recv() else { return };
                self.handle(command);
            }
            self.look_after_jobs();
        }
    }

    /// The longest wait for a command from `now` on, until a job is asked for its progress or the runners of canceled
    /// installations are told again. `None` when the worker has neither.
    fn wait_from(&self, now: Instant) -> Option<Duration> {
        let progress = (!self.active.is_empty()).then_some(self.options.progress_interval);
        let until_retry = || self.canceled_at.map_or(Duration::ZERO, |tried| (tried + self.cancel_retry).saturating_duration_since(now));
        let retry = (!self.unheard.is_empty()).then(until_retry);
        progress.into_iter().chain(retry).min()
    }

    /// Ask once how each job is doing, and then tell the runners of canceled installations when it is time: once for all
    /// of them, since each can take [`CANCEL_TIMEOUT`].
    fn look_after_jobs(&mut self) {
        for active in std::mem::take(&mut self.active) {
            if let Some(active) = self.advance(active) {
                self.active.push(active);
            }
        }
        if self.canceled_at.is_none_or(|tried| tried.elapsed() >= self.cancel_retry) {
            self.cancel_unheard();
        }
    }

    fn handle(&mut self, command: Command) {
        match command {
            Command::Look { start, promise } => {
                if !promise.is_canceled() {
                    let outcome = self.look(start);
                    promise.finish(outcome);
                }
            }
            Command::Segment { picture, prompt, promise } => self.segment(picture, prompt, promise),
            Command::Models(promise) => {
                let list = self.connect_for(&promise).and_then(|_| self.call::<ModelList>(method::MODEL_LIST, &json!({})));
                promise.finish(list.map(|list| list.models));
            }
            Command::Install { model, promise } => {
                match self.connect_for(&promise).and_then(|_| self.call(method::MODEL_INSTALL, &ModelRef::new(model))) {
                    Ok(id) => self.follow(id, Work::Install(promise)),
                    Err(err) => promise.finish(Err(err)),
                }
            }
            Command::Remove { model, promise } => {
                let removed = self.connect_for(&promise).and_then(|_| self.call::<Map<String, Value>>(method::MODEL_REMOVE, &ModelRef::new(model)));
                promise.finish(removed.map(|_| ()));
            }
            Command::Forget(id) => {
                let kept = self.session.as_mut().and_then(|session| {
                    let at = session.pictures.iter().position(|(picture, _)| *picture == id)?;
                    Some(session.pictures.remove(at).1)
                });
                if let Some(ticket) = kept {
                    self.close_picture(&ticket);
                }
            }
        }
    }

    fn look(&mut self, start: bool) -> Result<Availability, RunnerError> {
        match self.connect(start) {
            Ok(capabilities) => Ok(Availability::Ready(capabilities)),
            Err(RunnerError::NotInstalled) => Ok(Availability::NotInstalled),
            Err(RunnerError::NotRunning) => Ok(Availability::NotRunning),
            Err(RunnerError::TooOld(range)) => Ok(Availability::TooOld(range)),
            Err(RunnerError::TooNew(range)) => Ok(Availability::TooNew(range)),
            Err(err) => Err(err),
        }
    }

    // Connecting.

    /// [`Worker::connect`] for a job. The app can cancel the job before this and while it goes on, and
    /// then the runner gets no request for it.
    fn connect_for<T>(&mut self, promise: &Promise<T>) -> Result<Capabilities, RunnerError> {
        if promise.is_canceled() {
            return Err(RunnerError::Canceled);
        }
        let capabilities = self.connect(self.options.start_on_demand)?;
        if promise.is_canceled() { Err(RunnerError::Canceled) } else { Ok(capabilities) }
    }

    /// Make sure there is a connection, and ask what the runner can do now.
    fn connect(&mut self, start: bool) -> Result<Capabilities, RunnerError> {
        self.cancel_unheard();
        if self.session.is_some() {
            match self.capabilities() {
                // The runner stopped since the last job: look for one again.
                Err(RunnerError::Lost) => {}
                other => return other,
            }
        }
        let runtime = self.runtime()?;
        if let Some(found) = self.find(&runtime)? {
            return Ok(found);
        }
        let program = self.program()?;
        if !start {
            return Err(RunnerError::NotRunning);
        }
        let env: Vec<(&str, &str)> = program.env.iter().map(|(key, value)| (key.as_str(), value.as_str())).collect();
        let timeout = self.options.answer_timeout;
        let launched = launch::launch_at_within(PROGRAM, &program.path, &program.args, &env, Some(&runtime), timeout, &mut |_| {});
        // Another app may have started a runner at the same moment. Then the one started here can
        // have ended, and the other one is used.
        match (self.find(&runtime)?, launched) {
            (Some(found), _) => Ok(found),
            (None, Ok(_)) => Err(RunnerError::Start("the program is not a runner".into())),
            (None, Err(err)) => Err(RunnerError::Start(err.to_string())),
        }
    }

    /// The folder where programs that run leave their records.
    fn runtime(&self) -> Result<RuntimeDir, RunnerError> {
        match &self.options.runtime {
            Some(runtime) => Ok(runtime.clone()),
            None => RuntimeDir::resolve().map_err(|err| RunnerError::Start(err.to_string())),
        }
    }

    /// The program that starts the runner. [`RunnerError::NotInstalled`] when there is none.
    fn program(&self) -> Result<Program, RunnerError> {
        match &self.options.program {
            Some(program) if program.path.is_file() => Ok(program.clone()),
            Some(_) => Err(RunnerError::NotInstalled),
            None => {
                let path: PathBuf = launch::resolve(PROGRAM).map_err(RunnerError::from_link)?;
                Ok(Program { path, ..Program::default() })
            }
        }
    }

    /// Connect to a runner that is running, the one started last if there are several. `Ok(None)` when
    /// there is none.
    fn find(&mut self, runtime: &RuntimeDir) -> Result<Option<Capabilities>, RunnerError> {
        let mut runners: Vec<_> = scan(runtime)?.into_iter().filter(is_runner).collect();
        runners.sort_by_key(|record| std::cmp::Reverse((record.started, record.pid)));
        let mut refusal = None;
        for record in runners {
            match self.open(record).and_then(|()| self.capabilities()) {
                Ok(capabilities) => return Ok(Some(capabilities)),
                // It ended after its record was read.
                Err(RunnerError::Lost) => {}
                Err(err) => {
                    refusal.get_or_insert(err);
                }
            }
            self.session = None;
        }
        refusal.map_or(Ok(None), Err)
    }

    /// A new control connection to the program of `record`, made and answered within `limit`.
    fn client_of(&self, record: &InstanceRecord, limit: Duration) -> Result<Client, RunnerError> {
        let mut client = Client::connect_within(record, limit).map_err(RunnerError::from_link)?;
        let identity = HelloClient {
            app: self.options.app.clone(),
            app_version: self.options.app_version.clone(),
            pid: std::process::id(),
            instance: craft_ipc::random_uuid().map_err(RunnerError::from_link)?,
            protocol_min: wire::PROTOCOL_MIN,
            protocol_max: wire::PROTOCOL_MAX,
        };
        client.hello(&identity).map_err(RunnerError::from_link)?;
        Ok(client)
    }

    fn open(&mut self, record: InstanceRecord) -> Result<(), RunnerError> {
        let mut client = self.client_of(&record, self.options.answer_timeout)?;
        // A server closes a connection that is quiet for an hour, unless it has a subscription.
        client.subscribe(&["app.closing"]).map_err(RunnerError::from_link)?;
        self.sessions += 1;
        self.session = Some(Session { number: self.sessions, client, record, pictures: Vec::new() });
        Ok(())
    }

    fn capabilities(&mut self) -> Result<Capabilities, RunnerError> {
        let capabilities: Capabilities = self.call(method::CAPABILITIES, &CapabilitiesRequest::new(ProtocolRange::SUPPORTED))?;
        let chosen = ProtocolRange { min: capabilities.protocol, max: capabilities.protocol };
        if ProtocolRange::SUPPORTED.newest_common(chosen).is_none() {
            return Err(RunnerError::other_protocol(chosen, ProtocolRange::SUPPORTED));
        }
        Ok(capabilities)
    }

    /// One request. An error of the connection ends the session, and with it the jobs it had.
    fn call<T: DeserializeOwned>(&mut self, method: &str, params: &impl Serialize) -> Result<T, RunnerError> {
        let params = serde_json::to_value(params).map_err(|err| RunnerError::Answer(err.to_string()))?;
        let timeout = self.options.answer_timeout;
        self.on_session(|client| client.call_reply(method, params, timeout))
            .and_then(|value| serde_json::from_value(value).map_err(|err| RunnerError::Answer(format!("{method}: {err}"))))
    }

    fn on_session<T>(&mut self, run: impl FnOnce(&mut Client) -> Result<Result<T, craft_ipc::ErrorObject>, LinkError>) -> Result<T, RunnerError> {
        let session = self.session.as_mut().ok_or(RunnerError::Lost)?;
        match run(&mut session.client) {
            Ok(answer) => answer.map_err(RunnerError::from_refusal),
            Err(err) => {
                self.session = None;
                Err(RunnerError::from_link(err))
            }
        }
    }

    // Jobs.

    fn segment(&mut self, picture: Arc<HeldPicture>, prompt: Prompt, promise: Promise<Segmented>) {
        match self.start_segment(&picture, prompt, &promise) {
            Ok((id, ticket)) => self.follow(id, Work::Segment { picture, ticket, promise }),
            Err(err) => promise.finish(Err(err)),
        }
    }

    fn start_segment(&mut self, picture: &HeldPicture, prompt: Prompt, promise: &Promise<Segmented>) -> Result<(JobRef, String), RunnerError> {
        let capabilities = self.connect_for(promise)?;
        let support = capabilities.job(&JobType::Segment).ok_or(RunnerError::NotOffered(JobType::Segment))?;
        if !support.ready {
            return Err(RunnerError::NotReady { job: JobType::Segment, missing: support.missing.clone() });
        }
        let ticket = self.send_picture(picture, promise)?;
        if promise.is_canceled() {
            return Err(RunnerError::Canceled);
        }
        let id = self.call(method::JOB_START, &JobRequest::Segment(SegmentRequest::new(ticket.clone(), prompt)))?;
        Ok((id, ticket))
    }

    /// The ticket of the picture. The pixels are sent when the runner does not have them.
    fn send_picture(&mut self, picture: &HeldPicture, promise: &Promise<Segmented>) -> Result<String, RunnerError> {
        self.make_room(picture.id);
        let session = self.session.as_mut().ok_or(RunnerError::Lost)?;
        if let Some(at) = session.pictures.iter().position(|(id, _)| *id == picture.id) {
            let known = session.pictures.remove(at);
            let ticket = known.1.clone();
            session.pictures.push(known);
            return Ok(ticket);
        }
        let record = session.record.clone();
        let timeout = self.options.answer_timeout;
        let layout = picture.picture.layout();
        let ticket = self.on_session(|client| client.picture_open(&layout, timeout))?;
        let sent = PictureClient::attach(&record, &ticket, timeout).and_then(|mut bulk| bulk.send(&picture.picture, promise.cancel_flag()));
        let err = match sent {
            Ok(Ok(())) => {
                if let Some(session) = &mut self.session {
                    session.pictures.push((picture.id, ticket.clone()));
                }
                return Ok(ticket);
            }
            Ok(Err(message)) => RunnerError::Refused { code: String::new(), message },
            Err(_) if promise.is_canceled() => RunnerError::Canceled,
            Err(err) => RunnerError::from_link(err),
        };
        self.close_picture(&ticket);
        Err(err)
    }

    /// Close the pictures that were used longest ago and have no job, until there is room for one more.
    fn make_room(&mut self, wanted: u64) {
        while let Some(session) = &mut self.session {
            if session.pictures.len() < KEPT_PICTURES || session.pictures.iter().any(|(id, _)| *id == wanted) {
                return;
            }
            let busy = |ticket: &str| self.active.iter().any(|active| matches!(&active.work, Work::Segment { ticket: used, .. } if used == ticket));
            let Some(at) = session.pictures.iter().position(|(_, ticket)| !busy(ticket)) else { return };
            let (_, ticket) = session.pictures.remove(at);
            self.close_picture(&ticket);
        }
    }

    fn close_picture(&mut self, ticket: &str) {
        let timeout = self.options.answer_timeout;
        // The picture ends with the connection too, so a refusal here needs no answer.
        let _ = self.on_session(|client| client.picture_close(ticket, timeout));
    }

    fn follow(&mut self, id: JobRef, work: Work) {
        match &self.session {
            Some(session) => self.active.push(Active { session: session.number, runner: session.record.clone(), id, work }),
            None => work.fail(RunnerError::Lost),
        }
    }

    /// Ask once how a job is doing. Gives it back while it goes on.
    fn advance(&mut self, active: Active) -> Option<Active> {
        let is_connected = self.session.as_ref().is_some_and(|session| session.number == active.session);
        if active.work.is_canceled() {
            self.cancel_active(active, is_connected);
            return None;
        }
        if !is_connected {
            active.work.fail(RunnerError::Lost);
            return None;
        }
        let progress: JobProgress = match self.call(method::JOB_PROGRESS, &active.id) {
            Ok(progress) => progress,
            Err(_) if active.work.is_canceled() => {
                let is_connected = self.session.is_some();
                self.cancel_active(active, is_connected);
                return None;
            }
            Err(err) => {
                active.work.fail(err);
                // The connection can still be open, and the runner would go on with the job.
                self.release_job(&active.id);
                return None;
            }
        };
        match progress.state {
            JobState::Waiting => {
                active.work.progress(JobStatus::Waiting);
                return Some(active);
            }
            JobState::Running => {
                // The share is only for a person to look at, so a wrong one does not end the job.
                let share = progress.fraction.filter(|share| (0.0..=1.0).contains(share));
                active.work.progress(JobStatus::Running(share));
                return Some(active);
            }
            JobState::Done => self.finish(&active.id, active.work),
            JobState::Failed => active.work.fail(RunnerError::Failed(progress.error.unwrap_or_else(|| "the job failed".into()))),
            JobState::Canceled => active.work.fail(RunnerError::Canceled),
        }
        self.release_job(&active.id);
        None
    }

    /// End a job that the app has canceled. A runner ends a picture job itself where the connection is lost, but not an
    /// installation, which [`Worker::look_after_jobs`] tells it of.
    fn cancel_active(&mut self, active: Active, is_connected: bool) {
        if is_connected {
            self.release_job(&active.id);
            if self.session.is_some() {
                return;
            }
        }
        if matches!(active.work, Work::Install(_)) {
            self.unheard.push((active.runner, active.id));
            self.canceled_at = None;
        }
    }

    /// Tell each runner of its installations that were canceled while it had no connection, over a connection of its own:
    /// the app can have another runner now. Those of a runner that ended have ended too.
    fn cancel_unheard(&mut self) {
        if self.unheard.is_empty() {
            return;
        }
        // Where the records cannot be read, the next try waits as long as after an answer that did not come.
        if let Ok(running) = self.runtime().and_then(|runtime| scan(&runtime)) {
            let mut unheard = std::mem::take(&mut self.unheard);
            unheard.retain(|(runner, id)| running.iter().any(|record| record.instance == runner.instance) && !self.hears_cancel(runner, id));
            self.unheard = unheard;
        }
        self.canceled_at = Some(Instant::now());
    }

    /// Whether `runner` answers the cancel of the job `id`, also with a refusal, since the job can have ended before.
    fn hears_cancel(&self, runner: &InstanceRecord, id: &JobRef) -> bool {
        let limit = self.options.answer_timeout.min(CANCEL_TIMEOUT);
        let cancel = |mut client: Client| {
            let params = serde_json::to_value(id).map_err(|err| RunnerError::Answer(err.to_string()))?;
            client.call_reply(method::JOB_CANCEL, params, limit).map_err(RunnerError::from_link)
        };
        self.client_of(runner, limit).and_then(cancel).is_ok()
    }

    fn finish(&mut self, id: &JobRef, work: Work) {
        match work {
            Work::Segment { picture, ticket, promise } => {
                let outcome = self.fetch_mask(id, &picture, &ticket, &promise);
                promise.finish(outcome);
            }
            Work::Install(promise) => promise.finish(Ok(())),
        }
    }

    fn fetch_mask(&mut self, id: &JobRef, picture: &HeldPicture, ticket: &str, promise: &Promise<Segmented>) -> Result<Segmented, RunnerError> {
        let result: JobResult = self.call(method::JOB_RESULT, id)?;
        if result.origin.model.as_deref().is_none_or(str::is_empty) && result.origin.service.as_deref().is_none_or(str::is_empty) {
            return Err(RunnerError::Answer("the result must name a model or service".into()));
        }
        let JobOutput::Segment { w, h } = result.output;
        let size = picture.picture.layout();
        if (w, h) != (size.w(), size.h()) {
            return Err(RunnerError::Answer("the mask does not have the size of the picture".into()));
        }
        let layout = PictureLayout::packed(w, h, PictureFormat::Gray8).map_err(RunnerError::from_link)?;
        let session = self.session.as_ref().ok_or(RunnerError::Lost)?;
        let fetched = PictureClient::attach(&session.record, ticket, self.options.answer_timeout)
            .and_then(|mut bulk| bulk.result(&id.id, &layout, promise.cancel_flag()));
        match fetched {
            Ok(Ok(mask)) => Ok(Segmented { mask: Mask { w, h, pixels: mask.into_pixels() }, origin: result.origin }),
            Ok(Err(message)) => Err(RunnerError::Refused { code: String::new(), message }),
            Err(_) if promise.is_canceled() => Err(RunnerError::Canceled),
            Err(err) => Err(RunnerError::from_link(err)),
        }
    }

    /// End a job that goes on, or release what the runner keeps of one that has ended.
    fn release_job(&mut self, id: &JobRef) {
        // The runner may have released the job already.
        let _: Result<Value, RunnerError> = self.call(method::JOB_CANCEL, id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_runner_does_jobs_and_takes_pictures() {
        for (caps, runner) in [(vec!["runner", "pictures"], true), (vec!["runner"], false), (vec!["pictures", "hub"], false)] {
            let mut record = InstanceRecord::new("any-name", "1", 1, craft_ipc::Endpoint::Tcp { port: 1 }).unwrap();
            for cap in &caps {
                record.add_cap(cap).unwrap();
            }
            assert_eq!(is_runner(&record), runner, "{caps:?}");
        }
    }

    #[test]
    fn a_connection_whose_answer_is_late_is_left_and_the_next_request_makes_a_new_one() {
        let stand_in = crate::testing::StandInRunner::start().unwrap();
        let options = stand_in.options();
        let limit = options.answer_timeout;
        let (_commands, inbox) = mpsc::channel();
        let mut worker = Worker::new(options, inbox);
        assert!(matches!(worker.look(false), Ok(Availability::Ready(_))));
        stand_in.pause();
        worker.options.answer_timeout = Duration::ZERO;
        assert_eq!(worker.look(false), Err(RunnerError::TimedOut));
        assert!(stand_in.wait_for_call(method::CAPABILITIES, 2), "the request was sent");
        assert!(worker.session.is_none(), "the late answer is not taken for the next one");
        stand_in.resume();
        worker.options.answer_timeout = limit;
        assert!(matches!(worker.look(false), Ok(Availability::Ready(_))));
        assert_eq!(worker.sessions, 2);
    }

    /// A stand-in that holds an installation, the worker that follows it, and the job of the app.
    fn installing() -> (crate::testing::StandInRunner, Worker, crate::Job<()>) {
        let stand_in = crate::testing::StandInRunner::start().unwrap();
        let (worker, job) = install_on(&stand_in);
        (stand_in, worker, job)
    }

    fn install_on(stand_in: &crate::testing::StandInRunner) -> (Worker, crate::Job<()>) {
        stand_in.hold(None);
        let mut worker = Worker::new(stand_in.options(), mpsc::channel().1);
        let job = install(&mut worker);
        assert_eq!(worker.active.len(), 1);
        (worker, job)
    }

    /// Starts an installation of the first model.
    fn install(worker: &mut Worker) -> crate::Job<()> {
        let Ok(list) = worker.connect(false).and_then(|_| worker.call::<ModelList>(method::MODEL_LIST, &json!({}))) else { panic!("no models") };
        let (job, promise) = crate::job::job(None);
        worker.handle(Command::Install { model: list.models[0].id.clone(), promise });
        job
    }

    fn cancels(stand_in: &crate::testing::StandInRunner) -> usize {
        stand_in.calls().iter().filter(|call| *call == method::JOB_CANCEL).count()
    }

    #[test]
    fn an_installation_that_is_canceled_after_the_connection_is_lost_ends_on_a_new_one() {
        let (stand_in, mut worker, job) = installing();
        worker.session = None;
        job.cancel();
        worker.look_after_jobs();
        assert!(worker.active.is_empty());
        assert_eq!((cancels(&stand_in), worker.unheard.len()), (1, 0));
        assert_eq!(job.take(), Some(Err(RunnerError::Canceled)));
    }

    /// The runner that has the installation hears of the cancel, and the connection to the other one stays.
    #[test]
    fn a_canceled_installation_ends_on_its_own_runner_when_the_app_has_another_one() {
        // The path of a socket has at most 103 bytes on macOS, where the temporary folder takes about 50.
        let folder = std::env::temp_dir().join(format!("crn-two-{}", std::process::id()));
        let first = crate::testing::StandInRunner::start_in(&folder, "first").unwrap();
        let (mut worker, job) = install_on(&first);
        let second = crate::testing::StandInRunner::start_in(&folder, "second").unwrap();
        let record = scan(&worker.runtime().unwrap()).unwrap().into_iter().find(|record| record.app == "second").unwrap();
        worker.open(record).unwrap();
        job.cancel();
        worker.look_after_jobs();
        assert!(worker.active.is_empty());
        assert_eq!((cancels(&first), cancels(&second), worker.unheard.len()), (1, 0, 0));
        assert_eq!(worker.session.as_ref().map(|session| session.record.app.as_str()), Some("second"));
        drop((first, second));
        std::fs::remove_dir_all(&folder).unwrap();
    }

    /// The app asks for nothing after the cancel, and the runner answers again later.
    #[test]
    fn an_idle_worker_tells_the_runner_of_a_canceled_installation_once_it_answers() {
        tells_the_runner_later(false, |_| None);
    }

    /// The app has dropped its [`crate::Runner`], and the worker still tries until the runner answers.
    #[test]
    fn a_worker_that_the_app_has_left_tells_the_runner_of_a_canceled_installation_once_it_answers() {
        tells_the_runner_later(true, |_| None);
    }

    /// Another job that goes on does not hold the cancel up.
    #[test]
    fn a_busy_worker_tells_the_runner_of_a_canceled_installation_once_it_answers() {
        tells_the_runner_later(false, |worker| {
            let other = crate::testing::StandInRunner::start().unwrap();
            let (busy, job) = install_on(&other);
            worker.session = busy.session;
            worker.active = busy.active;
            Some((other, job))
        });
    }

    /// Cancels an installation whose runner does not answer, gives the worker what `busy` does, and runs it once the runner
    /// answers again. `app_left`: the app gives no more commands by then.
    fn tells_the_runner_later(app_left: bool, busy: impl FnOnce(&mut Worker) -> Option<(crate::testing::StandInRunner, crate::Job<()>)>) {
        let (stand_in, mut worker, job) = installing();
        let limit = std::mem::take(&mut worker.options.answer_timeout);
        stand_in.pause();
        job.cancel();
        worker.look_after_jobs();
        assert!(worker.active.is_empty());
        assert_eq!(worker.unheard.len(), 1);
        assert!(stand_in.wait_for_call(method::JOB_CANCEL, 1), "the request was sent");
        stand_in.resume();
        worker.options.answer_timeout = limit;
        worker.cancel_retry = Duration::ZERO;
        let other = busy(&mut worker);
        let (commands, inbox) = mpsc::channel();
        worker.commands = inbox;
        let commands = (!app_left).then_some(commands);
        let running = std::thread::spawn(move || worker.run());
        assert!(stand_in.wait_for_call(method::JOB_CANCEL, 2), "the runner was asked again");
        // The job of the other runner ends with it.
        if let Some((other, _)) = &other {
            other.stop();
        }
        drop(commands);
        running.join().unwrap();
    }

    /// A command that comes in between does not start the wait for the next try again, and a job's progress does not end
    /// later than the try is due.
    #[test]
    fn the_next_try_to_cancel_an_installation_is_due_a_fixed_time_after_the_last_one() {
        let (_stand_in, mut worker, _job) = installing();
        worker.options.progress_interval = Duration::from_secs(4);
        worker.cancel_retry = Duration::from_secs(10);
        let tried = Instant::now();
        let after = |seconds: u64| tried + Duration::from_secs(seconds);
        assert_eq!(worker.wait_from(tried), Some(Duration::from_secs(4)), "the job's progress alone");
        let active = worker.active.remove(0);
        assert_eq!(worker.wait_from(tried), None, "nothing to look after");
        worker.unheard.push((active.runner.clone(), active.id.clone()));
        assert_eq!(worker.wait_from(tried), Some(Duration::ZERO), "a cancel that was not tried yet");
        worker.canceled_at = Some(tried);
        assert_eq!([0, 9, 10, 11].map(|seconds| worker.wait_from(after(seconds))), [10, 1, 0, 0].map(|left| Some(Duration::from_secs(left))));
        worker.active.push(active);
        assert_eq!([0, 9].map(|seconds| worker.wait_from(after(seconds))), [4, 1].map(|left| Some(Duration::from_secs(left))));
    }

    /// Each try can take [`CANCEL_TIMEOUT`], so installations that are canceled together get one each.
    #[test]
    fn installations_that_are_canceled_together_are_tried_once_each() {
        let (_stand_in, mut worker, first) = installing();
        let jobs = [first, install(&mut worker), install(&mut worker)];
        // In place of their runner, which still runs, a server that ends each connection at once.
        let server = std::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).unwrap();
        let address = server.local_addr().unwrap();
        for active in &mut worker.active {
            active.runner.endpoint = craft_ipc::Endpoint::Tcp { port: address.port() };
        }
        let is_done = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let tries = std::thread::spawn({
            let is_done = is_done.clone();
            move || server.incoming().take_while(|_| !is_done.load(std::sync::atomic::Ordering::SeqCst)).count()
        });
        worker.session = None;
        for job in &jobs {
            job.cancel();
        }
        worker.look_after_jobs();
        assert_eq!((worker.active.len(), worker.unheard.len()), (0, 3), "no runner has heard of them");
        is_done.store(true, std::sync::atomic::Ordering::SeqCst);
        drop(std::net::TcpStream::connect(address).unwrap());
        assert_eq!(tries.join().unwrap(), 3);
    }

    #[test]
    fn a_canceled_installation_waits_for_its_runner_to_answer_or_to_end() {
        for ends in [false, true] {
            let (stand_in, mut worker, job) = installing();
            let limit = std::mem::take(&mut worker.options.answer_timeout);
            stand_in.pause();
            job.cancel();
            worker.look_after_jobs();
            assert!(worker.active.is_empty());
            assert_eq!(worker.unheard.len(), 1, "the runner did not answer");
            assert!(stand_in.wait_for_call(method::JOB_CANCEL, 1), "the request was sent");
            stand_in.resume();
            worker.options.answer_timeout = limit;
            if ends {
                stand_in.stop();
            }
            assert_eq!(matches!(worker.look(false), Ok(Availability::Ready(_))), !ends);
            assert_eq!(worker.unheard.len(), 0, "ends: {ends}");
            assert!(ends || stand_in.wait_for_call(method::JOB_CANCEL, 2), "the runner was asked again");
        }
    }
}
