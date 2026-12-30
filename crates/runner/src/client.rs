//! What an app calls. The work is in [`crate::worker`].

use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, mpsc};
use std::time::Duration;

use craft_ipc::RuntimeDir;
use craft_ipc::picture::{Picture, PictureFormat, PictureLayout};

use crate::error::RunnerError;
use crate::job::{Job, OnChange, job};
use crate::protocol::{Capabilities, ModelInfo, Origin, Prompt, ProtocolRange};
use crate::worker::{Command, Worker};

/// The name of the program that is started when no runner is running. A runner that is already
/// running is found by [`RUNNER_CAP`](crate::protocol::RUNNER_CAP) and
/// [`PICTURES_CAP`](craft_ipc::picture::PICTURES_CAP), whatever its name is.
pub const PROGRAM: &str = "sidecraft";

/// A program to start in place of the installed [`PROGRAM`]. It must publish its instance record
/// under the name [`PROGRAM`].
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Program {
    /// The absolute path. A path with no file counts as not installed.
    pub path: PathBuf,
    /// The arguments.
    pub args: Vec<OsString>,
    /// Environment variables to add.
    pub env: Vec<(String, String)>,
}

impl std::fmt::Debug for Program {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let env: Vec<_> = self.env.iter().map(|(name, _)| name).collect();
        f.debug_struct("Program").field("path", &self.path).field("args", &self.args).field("env", &env).finish()
    }
}

/// How [`Runner`] works.
#[derive(Clone)]
#[non_exhaustive]
pub struct RunnerOptions {
    /// The app's name, as in its own instance record.
    pub app: String,
    /// The app's version.
    pub app_version: String,
    /// Whether a job starts the runner when it is installed and not running. On by default.
    pub start_on_demand: bool,
    /// Called after each change of a job, on the thread that does the work. An app asks for a new frame
    /// here. The app's own call of [`Job::cancel`], and a request that is refused at once, do not call it.
    /// A panic in it ends the worker thread. Unfinished and later jobs end with
    /// [`RunnerError::Lost`]. Finished jobs keep their outcomes.
    pub on_change: Option<Arc<dyn Fn() + Send + Sync>>,
    /// How long to wait for one answer, 30 seconds by default and at most 60. A transfer gets one more
    /// second for each 8 MiB. A program that is started has 15 seconds to publish its instance record,
    /// whatever this is.
    pub answer_timeout: Duration,
    /// How long to wait before the running jobs are asked for their progress again, 50 milliseconds by
    /// default and at least 1. A new request ends the wait early.
    pub progress_interval: Duration,
    /// The folder with the instance records. `None` is the folder of the user.
    pub runtime: Option<RuntimeDir>,
    /// The program to start. `None` looks for the installed one.
    pub program: Option<Program>,
}

impl std::fmt::Debug for RunnerOptions {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RunnerOptions")
            .field("app", &self.app)
            .field("start_on_demand", &self.start_on_demand)
            .field("runtime", &self.runtime)
            .field("program", &self.program)
            .finish_non_exhaustive()
    }
}

impl RunnerOptions {
    /// The defaults for this app.
    pub fn new(app: impl Into<String>, app_version: impl Into<String>) -> Self {
        Self {
            app: app.into(),
            app_version: app_version.into(),
            start_on_demand: true,
            on_change: None,
            answer_timeout: Duration::from_secs(30),
            progress_interval: Duration::from_millis(50),
            runtime: None,
            program: None,
        }
    }
}

/// Whether there is a runner. None of these is an error.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Availability {
    /// No runner is running and none is installed.
    NotInstalled,
    /// A runner is installed and not running.
    NotRunning,
    /// A runner is running, and this is what it can do.
    Ready(Capabilities),
    /// The runner must be updated. It speaks these protocol versions.
    TooOld(ProtocolRange),
    /// The app must be updated. The runner speaks these protocol versions.
    TooNew(ProtocolRange),
}

/// A mask with the size of the picture it was made from. A pixel is 255 inside the object and 0
/// outside, with the values between on the edge.
#[derive(Clone, PartialEq, Eq)]
pub struct Mask {
    pub(crate) w: u32,
    pub(crate) h: u32,
    pub(crate) pixels: Vec<u8>,
}

impl std::fmt::Debug for Mask {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Mask").field("w", &self.w).field("h", &self.h).finish_non_exhaustive()
    }
}

impl Mask {
    /// Width in pixels.
    pub const fn w(&self) -> u32 {
        self.w
    }

    /// Height in pixels.
    pub const fn h(&self) -> u32 {
        self.h
    }

    /// The rows from the top, `w` bytes each.
    pub fn pixels(&self) -> &[u8] {
        &self.pixels
    }

    /// The rows, without a copy.
    pub fn into_pixels(self) -> Vec<u8> {
        self.pixels
    }
}

/// The result of [`Runner::segment`].
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Segmented {
    /// The object.
    pub mask: Mask,
    /// Which model or service made it, and whether anything left the computer.
    pub origin: Origin,
}

/// A picture for one or more jobs. The runner gets it with the first job and keeps it for the next
/// ones. It is released when this handle and its jobs are gone. Clones are the same picture.
#[derive(Clone)]
pub struct PictureHandle {
    held: Arc<HeldPicture>,
}

impl std::fmt::Debug for PictureHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PictureHandle").field("layout", &self.held.picture.layout()).finish_non_exhaustive()
    }
}

/// The pixels stay here too, because a runner that was started again needs them again.
pub(crate) struct HeldPicture {
    pub(crate) id: u64,
    pub(crate) picture: Picture,
    /// The [`Runner`] that made it and releases it.
    runner: u64,
    commands: mpsc::Sender<Command>,
}

impl Drop for HeldPicture {
    fn drop(&mut self) {
        let _ = self.commands.send(Command::Forget(self.id));
    }
}

/// The connection of an app to the runner. Make one and keep it.
///
/// Making it starts nothing and connects to nothing. Every method returns at once. Except for
/// [`Runner::picture`] they give a [`Job`], and a thread of its own does the work. A runner that stops ends the jobs it had with
/// [`RunnerError::Lost`], and the next job looks for a runner again. Jobs go on when this is dropped.
pub struct Runner {
    number: u64,
    commands: mpsc::Sender<Command>,
    on_change: Option<OnChange>,
    start_on_demand: bool,
}

impl std::fmt::Debug for Runner {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Runner").field("start_on_demand", &self.start_on_demand).finish_non_exhaustive()
    }
}

impl Runner {
    /// A connection with these options.
    pub fn new(options: RunnerOptions) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let number = NEXT.fetch_add(1, Ordering::Relaxed);
        let (commands, inbox) = mpsc::channel();
        let (on_change, start_on_demand) = (options.on_change.clone(), options.start_on_demand);
        // Without a thread the inbox is dropped here, and each job ends with `Lost`.
        let _ = std::thread::Builder::new().name("craft-runner".into()).spawn(move || Worker::new(options, inbox).run());
        Self { number, commands, on_change, start_on_demand }
    }

    /// Whether there is a runner, and what it can do. This starts no program.
    pub fn look(&self) -> Job<Availability> {
        self.hand_over(|promise| Command::Look { start: false, promise })
    }

    /// Like [`Runner::look`], and starts the runner when it is installed and not running, whatever
    /// [`RunnerOptions::start_on_demand`] is.
    pub fn start(&self) -> Job<Availability> {
        self.hand_over(|promise| Command::Look { start: true, promise })
    }

    /// A picture for jobs, `rows` of `stride` bytes with red, green, blue and alpha of 8 bits each and
    /// premultiplied alpha. `Err` when the bytes do not fit the size or are more than 256 MiB.
    pub fn picture(&self, w: u32, h: u32, stride: u32, rows: Vec<u8>) -> Result<PictureHandle, RunnerError> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let picture = PictureLayout::new(w, h, stride, PictureFormat::Rgba8Premul)
            .and_then(|layout| Picture::new(layout, rows))
            .map_err(|err| RunnerError::Picture(err.to_string()))?;
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        Ok(PictureHandle { held: Arc::new(HeldPicture { id, picture, runner: self.number, commands: self.commands.clone() }) })
    }

    /// Find an object in the picture. The picture must be one of this `Runner`.
    pub fn segment(&self, picture: &PictureHandle, prompt: Prompt) -> Job<Segmented> {
        let layout = picture.held.picture.layout();
        let usable = if picture.held.runner == self.number {
            prompt.check(layout.w(), layout.h()).map_err(RunnerError::Prompt)
        } else {
            Err(RunnerError::Picture("the picture belongs to another connection".into()))
        };
        if let Err(err) = usable {
            // The app sees the end of the job right here, so `on_change` is not called.
            let (job, promise) = job(None);
            promise.finish(Err(err));
            return job;
        }
        self.hand_over(|promise| Command::Segment { picture: Arc::clone(&picture.held), prompt, promise })
    }

    /// The models that the runner has or can install.
    pub fn models(&self) -> Job<Vec<ModelInfo>> {
        self.hand_over(Command::Models)
    }

    /// Install a model, which can download several gigabytes. The installation goes on when the job is
    /// dropped and when the app ends. [`Job::cancel`] ends it.
    ///
    /// Call this only for a person who asked for it in the app and saw the size and the license. It
    /// must not be reachable from a script, a plug-in or an AI agent, so do not make a command of the
    /// automation interface from it.
    pub fn install_model(&self, model: impl Into<String>) -> Job<()> {
        self.hand_over(|promise| Command::Install { model: model.into(), promise }).without_cancel_on_drop()
    }

    /// Delete an installed model. Dropping the job lets the removal continue. Once the runner
    /// receives the request, [`Job::cancel`] only changes the app's job outcome.
    ///
    /// Call this only for a person who asked for it in the app. It must not be reachable from a script,
    /// a plug-in or an AI agent, as with [`Runner::install_model`].
    pub fn remove_model(&self, model: impl Into<String>) -> Job<()> {
        self.hand_over(|promise| Command::Remove { model: model.into(), promise }).without_cancel_on_drop()
    }

    /// Give the worker a command. When the worker is gone, the promise is dropped with the command
    /// and the job ends with [`RunnerError::Lost`].
    fn hand_over<T>(&self, command: impl FnOnce(crate::job::Promise<T>) -> Command) -> Job<T> {
        let (job, promise) = job(self.on_change.clone());
        if let Err(unsent) = self.commands.send(command(promise)) {
            job.mute();
            drop(unsent);
        }
        job
    }
}
