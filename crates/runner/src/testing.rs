//! A stand-in for a runner, inside the test process.
//!
//! [`StandInRunner`] speaks the protocol over the real local transport and does its one job without
//! a model: a mask of clicks covers the pixels that have the color under an including click and not
//! the color under an excluding one, and a mask of a description covers the pixels that are not
//! fully transparent. A test holds its jobs, takes things away from it, stops it, and reads which
//! methods the app called.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, mpsc};
use std::time::Duration;

use craft_ipc::picture::{Picture, PictureFormat, PictureLayout, Pictures};
use craft_ipc::server::{Activate, Activation, ControlSink, Extensions, FrameOpen, Frames, Limits, Server, ServerConfig};
use craft_ipc::{LinkError, RuntimeDir};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value, json};

use crate::client::RunnerOptions;
use crate::protocol::{
    Capabilities, CapabilitiesRequest, Click, JobOutput, JobProgress, JobRef, JobRequest, JobResult, JobState, JobSupport, JobType, Missing,
    ModelInfo, ModelList, ModelRef, Origin, Prompt, ProtocolRange, ProtocolUnsupported, RUNNER_CAP, code, method,
};

/// The id of the one model that the stand-in has. It is installed at first.
pub const MODEL: &str = "stand-in-model";

/// Only a test that fails waits this long.
const HANG: Duration = Duration::from_secs(60);

/// An error reply: the code, the text and the data.
type Refusal = (&'static str, String, Value);

struct Work {
    /// The picture, for a job that ends with it.
    ticket: Option<String>,
    mask: Option<Picture>,
    /// The model that is not installed yet.
    install: Option<String>,
    /// How the job ended, once it has. `Err` is why it failed.
    ended: Option<Result<(), String>>,
}

impl Work {
    fn new(ticket: Option<String>, mask: Option<Picture>, install: Option<String>) -> Self {
        Self { ticket, mask, install, ended: None }
    }

    /// The mask of a job that has ended with one.
    fn result(&self) -> Option<&Picture> {
        self.mask.as_ref().filter(|_| self.ended == Some(Ok(())))
    }
}

struct State {
    protocol: ProtocolRange,
    jobs: Vec<JobSupport>,
    models: Vec<ModelInfo>,
    origin: Origin,
    held: bool,
    fraction: Option<f32>,
    failure: Option<String>,
    refuse_pictures: bool,
    pictures: HashMap<String, Option<Picture>>,
    work: HashMap<String, Work>,
    calls: Vec<String>,
    /// The results that a test gives, by method.
    answers: HashMap<String, Value>,
    /// The answers that wait while the stand-in is paused.
    paused: Option<Vec<(mpsc::Sender<Value>, Value)>>,
}

struct Desk {
    state: Mutex<State>,
    called: Condvar,
}

impl Desk {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// A runner for tests. See the [module](self) documentation. It ends when it is dropped.
pub struct StandInRunner {
    desk: Arc<Desk>,
    server: Mutex<Option<Server>>,
    runtime: RuntimeDir,
    /// Removed at the end.
    folder: Option<PathBuf>,
}

impl std::fmt::Debug for StandInRunner {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StandInRunner").field("runtime", &self.runtime).finish_non_exhaustive()
    }
}

impl StandInRunner {
    /// A stand-in with a folder of its own for its instance record, so an app finds it only with
    /// [`StandInRunner::options`].
    pub fn start() -> Result<Self, LinkError> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let number = NEXT.fetch_add(1, Ordering::Relaxed);
        let folder = std::env::temp_dir().join(format!("crn-{}-{number}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        // On Windows the pipe is named after the program and the process, so each has its own name.
        let mut stand_in = Self::start_in(&folder, &format!("stand-in-{number}"))?;
        stand_in.folder = Some(folder);
        Ok(stand_in)
    }

    /// A stand-in that publishes its instance record in `folder` under the name `app`.
    pub fn start_in(folder: &Path, app: &str) -> Result<Self, LinkError> {
        let runtime = RuntimeDir::at(folder)?;
        let mut model = ModelInfo::new(MODEL, "Stand-in model", true);
        model.jobs = vec![JobType::Segment];
        let state = State {
            protocol: ProtocolRange::SUPPORTED,
            jobs: vec![JobSupport::ready(JobType::Segment)],
            models: vec![model],
            origin: Origin::local("Stand-in model"),
            held: false,
            fraction: None,
            failure: None,
            refuse_pictures: false,
            pictures: HashMap::new(),
            work: HashMap::new(),
            calls: Vec::new(),
            answers: HashMap::new(),
            paused: None,
        };
        let desk = Arc::new(Desk { state: Mutex::new(state), called: Condvar::new() });
        let side = Arc::new(RunnerSide(Arc::clone(&desk)));
        let config = ServerConfig {
            app: app.into(),
            app_version: "0.0.1".into(),
            instance: None,
            runtime: Some(runtime.clone()),
            tcp_port: None,
            sink: Arc::clone(&side) as Arc<dyn ControlSink>,
            activate: Arc::clone(&side) as Arc<dyn Activate>,
            frames: Arc::clone(&side) as Arc<dyn Frames>,
        };
        let extensions = Extensions { assets: None, caps: vec![RUNNER_CAP.into()] };
        let server = Server::start_with_pictures(config, extensions, Limits::default(), side)?;
        Ok(Self { desk, server: Mutex::new(Some(server)), runtime, folder: None })
    }

    /// Options for a [`Runner`](crate::Runner) that finds this stand-in and starts no program.
    pub fn options(&self) -> RunnerOptions {
        let mut options = RunnerOptions::new("test-app", "0.0.1");
        options.runtime = Some(self.runtime.clone());
        options.start_on_demand = false;
        options
    }

    /// End the stand-in as if its program had stopped: every connection closes.
    pub fn stop(&self) {
        // The answers that wait are dropped, so no connection waits for them.
        self.desk.lock().paused = None;
        let server = self.server.lock().unwrap_or_else(PoisonError::into_inner).take();
        if let Some(server) = server {
            let _ = server.shutdown();
        }
    }

    /// Keep the jobs that start from now on running, with this share done, until
    /// [`StandInRunner::release`]. A job that starts without this has ended at once.
    pub fn hold(&self, fraction: Option<f32>) {
        let mut state = self.desk.lock();
        (state.held, state.fraction) = (true, fraction);
    }

    /// Let the jobs end.
    pub fn release(&self) {
        let mut state = self.desk.lock();
        state.held = false;
        end_jobs(&mut state);
    }

    /// Hold runner protocol replies until [`StandInRunner::resume`].
    /// `picture.open`, `picture.close`, and pixel transfers continue.
    pub fn pause(&self) {
        self.desk.lock().paused.get_or_insert_default();
    }

    /// Give the answers that waited.
    pub fn resume(&self) {
        for (answer, value) in self.desk.lock().paused.take().unwrap_or_default() {
            let _ = answer.send(value);
        }
    }

    /// Speak these protocol versions.
    pub fn set_protocol(&self, protocol: ProtocolRange) {
        self.desk.lock().protocol = protocol;
    }

    /// Report these job types.
    pub fn set_jobs(&self, jobs: Vec<JobSupport>) {
        self.desk.lock().jobs = jobs;
    }

    /// Say that this did the work.
    pub fn set_origin(&self, origin: Origin) {
        self.desk.lock().origin = origin;
    }

    /// End the jobs with this error. `None` lets them succeed. A job that has ended stays as it is.
    pub fn set_failure(&self, failure: Option<String>) {
        let mut state = self.desk.lock();
        state.failure = failure;
        end_jobs(&mut state);
    }

    /// Give this result for `method`, whatever the protocol says. The call still has its effect. `None`
    /// gives the real results again.
    pub fn set_answer(&self, method: &str, result: Option<Value>) {
        let mut state = self.desk.lock();
        match result {
            Some(result) => state.answers.insert(method.to_string(), result),
            None => state.answers.remove(method),
        };
    }

    /// Refuse each picture after it has arrived.
    pub fn refuse_pictures(&self, refuse: bool) {
        self.desk.lock().refuse_pictures = refuse;
    }

    /// The methods that were called so far, in order. A picture that arrived whole is `picture`, and a
    /// request for the pixels of a mask is `mask`.
    pub fn calls(&self) -> Vec<String> {
        self.desk.lock().calls.clone()
    }

    /// Wait until `method` has been called `times` times. `false` after a minute without it.
    pub fn wait_for_call(&self, method: &str, times: usize) -> bool {
        let count = |state: &State| state.calls.iter().filter(|call| *call == method).count();
        let waited = self.desk.called.wait_timeout_while(self.desk.lock(), HANG, |state| count(state) < times);
        !waited.unwrap_or_else(PoisonError::into_inner).1.timed_out()
    }

    /// The number of pictures and of jobs that the stand-in keeps.
    pub fn kept(&self) -> (usize, usize) {
        let state = self.desk.lock();
        (state.pictures.len(), state.work.len())
    }
}

impl Drop for StandInRunner {
    fn drop(&mut self) {
        self.stop();
        if let Some(folder) = &self.folder {
            let _ = std::fs::remove_dir_all(folder);
        }
    }
}

struct RunnerSide(Arc<Desk>);

impl RunnerSide {
    fn note(&self, state: &mut State, call: &str) {
        state.calls.push(call.to_string());
        self.0.called.notify_all();
    }
}

impl ControlSink for RunnerSide {
    fn submit(&self, method: String, params: Value) -> Option<mpsc::Receiver<Value>> {
        let mut state = self.0.lock();
        let reply = match answer(&mut state, &method, params) {
            Ok(result) => json!({"ok": true, "result": state.answers.get(&method).cloned().unwrap_or(result)}),
            Err((code, message, data)) => json!({"ok": false, "error": {"code": code, "message": message, "data": data}}),
        };
        let (sender, receiver) = mpsc::channel();
        match &mut state.paused {
            Some(waiting) => waiting.push((sender, reply)),
            None => {
                let _ = sender.send(reply);
            }
        }
        self.note(&mut state, &method);
        Some(receiver)
    }
}

impl Activate for RunnerSide {
    fn activate(&self, _token: Option<String>, _from_pid: Option<u32>, _open: Option<Value>) -> Activation {
        Activation::No
    }
}

impl Frames for RunnerSide {
    fn open(&self, _params: &Map<String, Value>) -> Result<FrameOpen, LinkError> {
        Err(LinkError::NotReady("a runner has no frames".into()))
    }

    fn render(&self, _ticket: &str, _header: &Value) -> Result<(Value, Vec<u8>), LinkError> {
        Err(LinkError::NotReady("a runner has no frames".into()))
    }

    fn close_ticket(&self, _ticket: &str) {}
}

impl Pictures for RunnerSide {
    fn open(&self, ticket: &str, layout: &PictureLayout) -> Result<(), LinkError> {
        if layout.format() != PictureFormat::Rgba8Premul {
            return Err(LinkError::BadParams("a picture must be rgba8_premul".into()));
        }
        self.0.lock().pictures.insert(ticket.to_string(), None);
        Ok(())
    }

    fn receive(&self, ticket: &str, picture: Picture) -> Result<(), LinkError> {
        let mut state = self.0.lock();
        if state.refuse_pictures {
            return Err(LinkError::NotReady("there is no memory for the picture".into()));
        }
        state.pictures.insert(ticket.to_string(), Some(picture));
        self.note(&mut state, "picture");
        Ok(())
    }

    fn result(&self, ticket: &str, id: &str) -> Result<Picture, LinkError> {
        let mut state = self.0.lock();
        self.note(&mut state, "mask");
        let work = state.work.get(id).filter(|work| work.ticket.as_deref() == Some(ticket));
        work.and_then(Work::result).cloned().ok_or_else(|| LinkError::BadParams("no such result".into()))
    }

    fn close(&self, ticket: &str) {
        let mut state = self.0.lock();
        state.pictures.remove(ticket);
        state.work.retain(|_, work| work.ticket.as_deref() != Some(ticket));
        self.note(&mut state, "picture.close");
    }
}

fn parse<T: DeserializeOwned>(params: Value) -> Result<T, Refusal> {
    serde_json::from_value(params).map_err(|err| (code::BAD_PARAMS, err.to_string(), json!({})))
}

fn reply(value: impl Serialize) -> Result<Value, Refusal> {
    serde_json::to_value(value).map_err(|err| ("internal", err.to_string(), json!({})))
}

fn unknown(what: &str) -> Refusal {
    (code::BAD_PARAMS, format!("unknown {what}"), json!({}))
}

fn answer(state: &mut State, method: &str, params: Value) -> Result<Value, Refusal> {
    match method {
        method::CAPABILITIES => {
            let app: CapabilitiesRequest = parse(params)?;
            match state.protocol.newest_common(app.protocol) {
                Some(protocol) => reply(Capabilities::new(protocol, state.jobs.clone())),
                None => {
                    let range = ProtocolUnsupported { server_min: state.protocol.min, server_max: state.protocol.max };
                    Err((code::PROTOCOL_UNSUPPORTED, "protocol not supported".into(), reply(range)?))
                }
            }
        }
        method::JOB_START => start_job(state, parse(params)?),
        method::JOB_PROGRESS => progress(state, &parse(params)?),
        method::JOB_RESULT => result(state, &parse(params)?),
        method::JOB_CANCEL => {
            let job: JobRef = parse(params)?;
            state.work.remove(&job.id).map(|_| json!({})).ok_or_else(|| unknown("job"))
        }
        method::MODEL_LIST => reply(ModelList::new(state.models.clone())),
        method::MODEL_INSTALL => {
            let ModelRef { model } = parse(params)?;
            if !state.models.iter().any(|known| known.id == model) {
                return Err(unknown("model"));
            }
            add_work(state, Work::new(None, None, Some(model)))
        }
        method::MODEL_REMOVE => {
            let ModelRef { model } = parse(params)?;
            set_installed(state, &model, false).then(|| json!({})).ok_or_else(|| unknown("model"))
        }
        _ => Err((code::UNKNOWN_METHOD, format!("unknown method {method}"), json!({}))),
    }
}

fn add_work(state: &mut State, work: Work) -> Result<Value, Refusal> {
    let id = craft_ipc::random_uuid().map_err(|err| ("internal", err.to_string(), json!({})))?;
    state.work.insert(id.clone(), work);
    end_jobs(state);
    reply(JobRef::new(id))
}

/// Mark a model, and the jobs it is for. `false` when there is no such model.
fn set_installed(state: &mut State, id: &str, installed: bool) -> bool {
    let Some(model) = state.models.iter_mut().find(|model| model.id == id) else { return false };
    model.installed = installed;
    for support in state.jobs.iter_mut().filter(|support| model.jobs.contains(&support.job)) {
        *support =
            if installed { JobSupport::ready(support.job.clone()) } else { JobSupport::missing(support.job.clone(), vec![Missing::model(id)]) };
    }
    true
}

fn start_job(state: &mut State, request: JobRequest) -> Result<Value, Refusal> {
    let JobRequest::Segment(request) = request;
    if !state.jobs.iter().any(|support| support.job == JobType::Segment && support.ready) {
        return Err((code::NOT_READY, "the job is not ready".into(), json!({})));
    }
    let picture = state.pictures.get(&request.picture).and_then(Option::as_ref).ok_or_else(|| unknown("picture"))?;
    let layout = picture.layout();
    request.prompt.check(layout.w(), layout.h()).map_err(|err| (code::BAD_PARAMS, err.to_string(), json!({})))?;
    let mask = mask(picture, &request.prompt).map_err(|err| (code::BAD_PARAMS, err.to_string(), json!({})))?;
    add_work(state, Work::new(Some(request.picture), Some(mask), None))
}

fn progress(state: &State, job: &JobRef) -> Result<Value, Refusal> {
    let work = state.work.get(&job.id).ok_or_else(|| unknown("job"))?;
    let mut progress = JobProgress::new(match &work.ended {
        None => JobState::Running,
        Some(Ok(())) => JobState::Done,
        Some(Err(_)) => JobState::Failed,
    });
    match &work.ended {
        None => progress.fraction = state.fraction,
        Some(ended) => progress.error = ended.as_ref().err().cloned(),
    }
    reply(progress)
}

/// End the jobs that go on, unless they are held. A job that has ended stays as it is.
fn end_jobs(state: &mut State) {
    if state.held {
        return;
    }
    let ended = state.failure.clone().map_or(Ok(()), Err);
    let mut models = Vec::new();
    for work in state.work.values_mut().filter(|work| work.ended.is_none()) {
        if ended.is_ok() {
            models.extend(work.install.take());
        }
        work.ended = Some(ended.clone());
    }
    for model in models {
        set_installed(state, &model, true);
    }
}

fn result(state: &State, job: &JobRef) -> Result<Value, Refusal> {
    let work = state.work.get(&job.id).ok_or_else(|| unknown("job"))?;
    let mask = work.result().ok_or_else(|| (code::BAD_PARAMS, "the job has no result".into(), json!({})))?;
    let (w, h) = (mask.layout().w(), mask.layout().h());
    reply(JobResult::new(state.origin.clone(), JobOutput::Segment { w, h }))
}

fn mask(picture: &Picture, prompt: &Prompt) -> Result<Picture, LinkError> {
    let layout = picture.layout();
    let (w, h, stride) = (layout.w() as usize, layout.h() as usize, layout.stride() as usize);
    let pixel = |x: usize, y: usize| picture.pixels().get(y * stride + x * 4..y * stride + x * 4 + 4).unwrap_or_default();
    // A click on the right or the bottom edge is on the last pixel.
    let under = |click: &Click| pixel((click.x as usize).min(w - 1), (click.y as usize).min(h - 1));
    let covers = |found: &[u8]| match prompt {
        Prompt::Clicks(clicks) => {
            let hit = |include: bool| clicks.iter().any(|click| click.include == include && under(click) == found);
            hit(true) && !hit(false)
        }
        Prompt::Description(_) => found.last().is_some_and(|alpha| *alpha > 0),
    };
    let mut pixels = Vec::with_capacity(w * h);
    for y in 0..h {
        pixels.extend((0..w).map(|x| if covers(pixel(x, y)) { 255 } else { 0 }));
    }
    Picture::new(PictureLayout::packed(layout.w(), layout.h(), PictureFormat::Gray8)?, pixels)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_job_that_has_ended_keeps_its_result() {
        let stand_in = StandInRunner::start().unwrap();
        let mut state = stand_in.desk.lock();
        let layout = PictureLayout::packed(1, 1, PictureFormat::Rgba8Premul).unwrap();
        state.pictures.insert("ticket".into(), Some(Picture::new(layout, vec![255; 4]).unwrap()));
        let start = json!({"job": "segment", "picture": "ticket", "prompt": {"description": "anything"}});
        let done = answer(&mut state, method::JOB_START, start.clone()).unwrap();
        state.failure = Some("no memory".into());
        let failed = answer(&mut state, method::JOB_START, start).unwrap();
        state.failure = None;
        end_jobs(&mut state);
        assert!(answer(&mut state, method::JOB_RESULT, done).is_ok());
        assert_eq!(answer(&mut state, method::JOB_RESULT, failed).unwrap_err().0, code::BAD_PARAMS);
    }
}
