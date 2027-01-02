//! The link host: the control server an app runs for agents while its settings let them in.
//!
//! [`AgentLink::sync`] runs on the UI thread and touches no file: it hands the token and connection
//! file work to the app's [`Jobs`] ([`work`]) and takes in what finished.

use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use craft_host::queue::{JobQueue, Priority, QueueOptions, QueueOrder};
use craft_host::{Jobs, ThreadJobs, Wake};
use craft_ui::runtime::motion;
use craft_ui::runtime::windows::WindowHost;
use egui::ViewportId;
use serde::{Serialize, Serializer};

use super::AgentSettings;
use crate::control::{ConnectionId, ControlRequest};
use crate::security;
use crate::server::{Listening, ServerLimits};
use work::{Job, Outcome, Report, Work};

pub(crate) mod work;

/// How long after a failed start [`AgentLink::sync`] tries again with the same settings, so
/// freeing a taken port is enough. A refused token file is not tried again: see [`AgentLink::sync`].
pub const RETRY: Duration = Duration::from_secs(5);

/// A token check that the system ended with a timeout may recover, but takes long each time, so it
/// is repeated less often than [`RETRY`] (photocraft#17006).
const TOKEN_RETRY: Duration = Duration::from_secs(60);

/// How long dropping the link waits for its last file work, the connection file's removal. A folder
/// that doesn't answer by then (a network drive that is gone) keeps the file, which names a port
/// nothing listens on.
const CLOSE_WAIT: Duration = Duration::from_secs(5);

/// How long recovery keeps a refusal with a matching token stamp. Recovery checks the file again
/// as soon as the stamp no longer matches.
const REFUSED_RECHECK: Duration = Duration::from_secs(60);

/// Why agents cannot connect, or what the app could not apply. `Display` is the English sentence
/// for logs and `ui.inspect`; the Agents page shows its own words.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum LinkProblem {
    /// Allow Agent Control is off.
    NotAllowed,
    /// The app has no settings folder (no home folder).
    NoSettingsFolder,
    /// The token file could not be read or written.
    TokenFile(String),
    /// The system ended a token-file operation with a timeout, as it does for a network drive that
    /// gave up, or another process has made the file and not finished it; a later attempt must check it again. The
    /// operations have no time limit of their own.
    TokenFileTimeout(String),
    /// The control server could not listen on `port`.
    Listen {
        /// The port asked for (0 is any).
        port: u16,
        /// Why.
        error: String,
    },
    /// The control port setting is outside 0..=65535; nothing listens.
    PortOutOfRange(u32),
    /// The connection file could not be checked or published.
    Publish(String),
    /// The app's own note ([`AgentLink::note`]), such as a folder it could not use.
    App(String),
}

impl fmt::Display for LinkProblem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotAllowed => f.write_str("Agents can't connect: Allow Agent Control is off in the preferences file."),
            Self::NoSettingsFolder => f.write_str("Agents can't connect: the app has no settings folder (no home folder)."),
            Self::TokenFile(e) | Self::TokenFileTimeout(e) => write!(f, "Agents can't connect: the token file could not be written: {e}"),
            Self::Listen { port, error } => write!(f, "Couldn't listen on 127.0.0.1:{port}: {error}"),
            Self::PortOutOfRange(port) => write!(f, "Agents can't connect: the control port {port} is outside 0 to 65535."),
            Self::Publish(e) => write!(f, "Couldn't publish the agent connection: {e}"),
            Self::App(note) => f.write_str(note),
        }
    }
}

/// Where the link stands, for the Agents page and `ui.inspect`. Serialised as
/// `{"port", "launchFlags", "error"}`, `error` being the problem's `Display` text, with
/// `"starting": true` while [`Self::starting`].
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct AgentLinkStatus {
    /// The port agents can connect on while the server runs.
    pub port: Option<u16>,
    /// The settings let agents in and the server is being started, off the UI thread. A retry of a
    /// failed start keeps showing [`Self::problem`] instead.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub starting: bool,
    /// The launch options (`--control`) manage the connection; the settings don't.
    pub launch_flags: bool,
    /// Why agents can't connect, or what could not be applied.
    #[serde(rename = "error", serialize_with = "problem_text")]
    pub problem: Option<LinkProblem>,
}

fn problem_text<S: Serializer>(problem: &Option<LinkProblem>, s: S) -> Result<S::Ok, S::Error> {
    match problem {
        Some(p) => s.collect_str(p),
        None => s.serialize_none(),
    }
}

/// What one [`AgentLink::sync`] did or found done, for the app to follow.
#[derive(Debug, Default)]
#[non_exhaustive]
pub struct LinkUpdate {
    /// A server started: its requests arrive here. The app drains it as its control channel.
    pub requests: Option<Receiver<ControlRequest>>,
    /// The server that ran stopped: the app drops its control channel.
    pub stopped: bool,
    /// The settings applied or the link's state changed: the app rebuilds what agents may read and
    /// write (its policy, its folders) from [`AgentLink::status`] and the settings.
    pub changed: bool,
}

/// The server while it runs.
struct Running {
    /// Names the server in this process ([`work::Started::id`]).
    id: u64,
    server: Listening,
    dir: PathBuf,
    /// The `controlPort` setting it was started for (0 is any).
    port_pref: u32,
}

/// The control server an app runs for agents while its settings let them in, and the connection
/// file the app's `<id>-cli mcp` finds it by. The token stays in the settings folder across
/// launches ([`super::TOKEN_FILE`]). Dropping the link stops the server and removes the connection
/// file if it still names this link's server, waiting at most 5 s for the folder to answer.
pub struct AgentLink {
    dir: Option<PathBuf>,
    app: String,
    running: Option<Running>,
    /// The server the launch options started; while it is there, the settings change nothing.
    launch: Option<Listening>,
    /// The settings of the last sync that ran, once one ran.
    applied: Option<Option<AgentSettings>>,
    retry_at: Option<Instant>,
    retry: Duration,
    /// [`REFUSED_RECHECK`], or a test's replacement.
    refused_recheck: Duration,
    /// When [`Self::sync`] next checks that the connection file still exists while the server runs.
    check_at: Option<Instant>,
    /// A start's result has not been taken in yet.
    starting: bool,
    /// A check's result has not been taken in yet.
    checking: bool,
    /// What the app reported about the applied settings ([`Self::note`]).
    noted: Option<LinkProblem>,
    /// Where the file work runs.
    jobs: Arc<dyn Jobs>,
    /// The limits of the servers it starts.
    limits: ServerLimits,
    /// Where the servers it starts report an ended connection.
    disconnected: Option<mpsc::Sender<ConnectionId>>,
    work: Arc<Work>,
    /// Runs [`Work::run`] on one lane of `jobs`; made with the first job. Every submission has the
    /// same key, so runs never overlap and one waiting run covers every job pushed before it.
    queue: Option<JobQueue<(), Vec<Report>>>,
    status: AgentLinkStatus,
}

impl fmt::Debug for AgentLink {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AgentLink").field("dir", &self.dir).field("status", &self.status).finish_non_exhaustive()
    }
}

impl AgentLink {
    /// A link that keeps its token and connection file in `settings_dir` and names `app` (the
    /// app's version string) in the connection file. Nothing runs until [`Self::sync`].
    pub fn new(settings_dir: Option<PathBuf>, app: impl Into<String>) -> Self {
        Self {
            dir: settings_dir,
            app: app.into(),
            running: None,
            launch: None,
            applied: None,
            retry_at: None,
            retry: RETRY,
            refused_recheck: REFUSED_RECHECK,
            check_at: None,
            starting: false,
            checking: false,
            noted: None,
            jobs: Arc::new(ThreadJobs),
            limits: ServerLimits::default(),
            disconnected: None,
            work: Arc::default(),
            queue: None,
            status: AgentLinkStatus::default(),
        }
    }

    /// Runs the link's file work on `jobs` instead of threads of its own (the default is
    /// [`ThreadJobs`]). With [`craft_host::InlineJobs`] each [`Self::sync`] and the drop do their
    /// work before they return, however long that takes, for a test that reads the result at once.
    /// Call it before the first sync.
    #[must_use]
    pub fn jobs(mut self, jobs: Arc<dyn Jobs>) -> Self {
        self.jobs = jobs;
        self
    }

    /// Serves agents under `limits` in place of the default ones. Call it before the first sync.
    #[must_use]
    pub fn limits(mut self, limits: ServerLimits) -> Self {
        self.limits = limits;
        self
    }

    /// Sends `disconnected` the id of each agent's connection that has ended, for every server the link starts, as
    /// the `disconnected` sender of [`crate::server::ServeOptions`] gets it. Call it before the first sync.
    #[must_use]
    pub fn disconnected(mut self, disconnected: mpsc::Sender<ConnectionId>) -> Self {
        self.disconnected = Some(disconnected);
        self
    }

    /// How many times recovery has checked the token file's permissions.
    #[doc(hidden)]
    pub fn token_checks(&self) -> u32 {
        self.work.token_checks()
    }

    /// The server `--control` started: the status names its port and the launch options, and
    /// [`Self::sync`] changes nothing.
    pub fn from_launch(server: Listening) -> Self {
        let mut link = Self::new(None, String::new());
        link.status = AgentLinkStatus { port: Some(server.addr.port()), launch_flags: true, ..AgentLinkStatus::default() };
        link.launch = Some(server);
        link
    }

    /// [`RETRY`] replaced by `delay`, so a test retries at once.
    #[doc(hidden)]
    pub fn retry_after(mut self, delay: Duration) -> Self {
        self.retry = delay;
        self
    }

    /// [`REFUSED_RECHECK`] replaced by `delay`, so a test sees an unchanged refused file checked again.
    #[doc(hidden)]
    pub fn refused_recheck_after(mut self, delay: Duration) -> Self {
        self.refused_recheck = delay;
        self
    }

    /// Brings the server in line with `want` (`None`: agents may not connect): start it, restart it
    /// on another port, stop it, or keep it while other settings change. Does nothing while `want`
    /// equals the last call's and no retry of a failed start is due.
    ///
    /// The files are read and written off the calling thread, on the link's [`Jobs`]
    /// ([`Self::jobs`]). A start or a check of the connection file ends later: the link asks the
    /// root window for a frame when its result changes something, and that frame's sync reports it
    /// ([`LinkUpdate::requests`], [`LinkUpdate::changed`]). A server that ran stops before sync
    /// returns; its connection file goes right after. A result the settings have overtaken is
    /// dropped, along with the server it made.
    ///
    /// A token file refused as it is (open to others, a damaged token) is replaced by a new one
    /// (`fresh_token`). One that still can't be used (a folder in its place, a folder that can't be
    /// written) schedules no retry: that lasts until someone changes it (photocraft#17006). A
    /// timed-out check is transient: it leaves the token untouched and schedules a slower retry.
    /// Changing the settings tries again, also when they change during a start that then fails.
    pub fn sync(&mut self, want: Option<&AgentSettings>, host: &WindowHost) -> LinkUpdate {
        let mut update = LinkUpdate::default();
        if self.launch.is_some() {
            return update;
        }
        let now = motion::now();
        let unchanged = self.applied.as_ref().is_some_and(|applied| applied.as_ref() == want);
        // A start is overtaken once it is for another port or agents are kept out, also when it ended since the last
        // sync. Other settings leave it alone, as they do a running server.
        let port_wanted = |want: Option<&AgentSettings>| want.filter(|w| w.allow_agent_control).map(|w| w.control_port);
        if self.starting && port_wanted(want) != port_wanted(self.applied.as_ref().and_then(Option::as_ref)) {
            self.cancel();
        }
        // Before the results are taken in: a start whose wake came before this is one of them.
        if self.starting && !unchanged {
            self.work.set_changed_meanwhile();
        }
        self.collect(host, &mut update);
        let start_kept = self.starting;
        if unchanged && self.retry_at.is_none_or(|at| now < at) {
            // A frame that came early used up the one asked for at the retry's time.
            if let Some(at) = self.retry_at {
                host.repaint_in(ViewportId::ROOT, (at - now).as_secs_f64());
            }
            self.check_connection(now, host);
        } else {
            let before = (self.status.clone(), self.applied.take().flatten());
            self.applied = Some(want.cloned());
            self.retry_at = None;
            let noted = if unchanged { None } else { self.noted.take() };
            // A retry keeps showing why the last try failed until it has ended. A server that keeps running keeps
            // its publish problem until a check has published it.
            let settled = !unchanged && !start_kept && !matches!(self.status.problem, Some(LinkProblem::Publish(_)));
            if settled || (noted.is_some() && noted == self.status.problem) {
                self.status.problem = None;
            }
            if let Err(problem) = self.apply(want, unchanged, host, &mut update) {
                self.status.problem = Some(problem);
            } else if self.running.is_some() {
                // The server kept running: a connection check that is due runs now, and the next one stays scheduled.
                self.check_connection(now, host);
            } else if !unchanged && !start_kept {
                self.status.problem = None;
            }
            self.status.starting = self.starting && self.status.problem.is_none();
            self.status.port = self.port();
            update.changed |= self.status != before.0 || want != before.1.as_ref();
        }
        if self.queue.as_ref().is_some_and(JobQueue::runs_inline) {
            self.collect(host, &mut update);
        }
        // A thread that could not start leaves the work waiting: try again later, also in an idle window.
        if let Some(queue) = self.queue.as_ref().filter(|queue| queue.counts().queued > 0) {
            queue.resume();
            host.repaint_in(ViewportId::ROOT, self.retry.as_secs_f64());
        }
        update
    }

    /// The running server's port.
    fn port(&self) -> Option<u16> {
        self.running.as_ref().map(|r| r.server.addr.port())
    }

    fn apply(&mut self, want: Option<&AgentSettings>, retrying: bool, host: &WindowHost, update: &mut LinkUpdate) -> Result<(), LinkProblem> {
        let Some(want) = want else {
            update.stopped = self.stop();
            return Ok(());
        };
        // Allow Agent Control off refuses every control server, this one as `--control`.
        if !want.allow_agent_control {
            update.stopped = self.stop();
            return Err(LinkProblem::NotAllowed);
        }
        let Some(dir) = self.dir.clone() else {
            update.stopped = self.stop();
            return Err(LinkProblem::NoSettingsFolder);
        };
        if self.starting || self.running.as_ref().is_some_and(|r| r.port_pref == want.control_port) {
            return Ok(());
        }
        update.stopped = self.stop();
        // A setting outside 0..=65535 names no port; a retry would not change that, so none is scheduled.
        let Ok(port) = u16::try_from(want.control_port) else {
            return Err(LinkProblem::PortOutOfRange(want.control_port));
        };
        self.starting = true;
        let changed_meanwhile = self.work.take_changed_meanwhile();
        let start = work::Start {
            generation: self.work.generation(),
            dir,
            port,
            port_pref: want.control_port,
            app: self.app.clone(),
            // Only a retry with the same settings reuses the token its failed start checked: after a
            // change (agents off and on again, another port) the file may hold another token by now.
            fresh: !retrying || changed_meanwhile,
            retry: self.retry,
            shown: if retrying { self.status.problem.clone() } else { None },
            limits: self.limits,
            disconnected: self.disconnected.clone(),
            host: host.clone(),
        };
        self.submit(Job::Start(start), host);
        Ok(())
    }

    /// Hands `job` to the queue, made with the first job: only a sync knows the window to wake.
    fn submit(&mut self, job: Job, host: &WindowHost) {
        self.queue.get_or_insert_with(|| {
            let (work, host) = (Arc::clone(&self.work), host.clone());
            // The queue wakes after every run; only a result that changes something needs a frame.
            let wake = Wake::new(move || {
                if let Some(seconds) = work.take_frame() {
                    host.repaint_in(ViewportId::ROOT, seconds);
                }
            });
            JobQueue::new(Arc::clone(&self.jobs), wake, QueueOptions { lanes: 1, name: "agent-link", order: QueueOrder::OldestFirst })
        });
        self.send(job);
    }

    /// [`Self::submit`] once the queue is there.
    fn send(&self, job: Job) {
        let Some(queue) = &self.queue else { return };
        self.work.push(job);
        let work = Arc::clone(&self.work);
        queue.submit((), Priority::VISIBLE, move |_| work.run());
    }

    /// Drops what the jobs under way will report, and stops the server of a start that this link has
    /// not taken in, also while its connection file is being written.
    fn cancel(&mut self) {
        self.starting = false;
        self.work.take_changed_meanwhile();
        self.checking = false;
        if let Some(started) = self.work.cancel() {
            self.take_down(started.id, started.server, started.dir);
        }
    }

    /// Stops the running server; whether one ran.
    fn stop(&mut self) -> bool {
        let Some(running) = self.running.take() else { return false };
        self.cancel();
        self.take_down(running.id, running.server, running.dir);
        true
    }

    /// Stops `server` now and has its connection file removed.
    fn take_down(&self, id: u64, server: Listening, dir: PathBuf) {
        let addr = server.addr;
        drop(server);
        self.send(Job::Remove { id, dir, port: addr.port() });
        log::info!("agent connection on {addr} stopped");
    }

    /// Takes in what the jobs have finished, and reports it in `update`.
    fn collect(&mut self, host: &WindowHost, update: &mut LinkUpdate) {
        while let Some(finished) = self.queue.as_ref().and_then(JobQueue::try_recv) {
            for Report { generation, ended, outcome } in finished.result {
                if generation != self.work.generation() {
                    continue;
                }
                let before = self.status.clone();
                match outcome {
                    Outcome::Start(result) => self.started(result, ended, host, update),
                    Outcome::Check(result) => self.checked(result),
                }
                update.changed |= self.status != before;
            }
        }
    }

    fn started(&mut self, result: Result<(), LinkProblem>, ended: Instant, host: &WindowHost, update: &mut LinkUpdate) {
        self.starting = false;
        self.status.starting = false;
        if let Err(problem) = result {
            log::warn!("{problem}");
            let delay = if self.work.is_changed_meanwhile() { Some(Duration::ZERO) } else { retry_delay(&problem, self.retry) };
            if let Some(delay) = delay {
                self.retry_at = Some(ended + delay);
                host.repaint_in(ViewportId::ROOT, delay.as_secs_f64());
            }
            self.status.problem = Some(problem);
        } else if let Some(work::Started { id, server, requests, dir, port_pref }) = self.work.take_started() {
            log::info!("agents can connect on {}", server.addr);
            self.work.take_changed_meanwhile();
            self.running = Some(Running { id, server, dir, port_pref });
            self.status.problem = self.noted.clone();
            update.requests = Some(requests);
            self.check_at = Some(motion::now() + self.retry);
            host.repaint_in(ViewportId::ROOT, self.retry.as_secs_f64());
        }
        self.status.port = self.port();
    }

    /// Has the connection file written again when it is missing while the server runs. Two windows
    /// that share a settings folder publish one file, and the window it names removes it when it
    /// closes; the window still open publishes itself again here. Checks at most once per retry
    /// interval ([`RETRY`]) and asks for a repaint for the next check, so an idle window still
    /// checks. No check is added while one is under way.
    fn check_connection(&mut self, now: Instant, host: &WindowHost) {
        let Some(running) = &self.running else { return };
        if let Some(at) = self.check_at.filter(|at| now < *at) {
            host.repaint_in(ViewportId::ROOT, (at - now).as_secs_f64());
            return;
        }
        self.check_at = Some(now + self.retry);
        host.repaint_in(ViewportId::ROOT, self.retry.as_secs_f64());
        if self.checking {
            return;
        }
        let check = work::Check {
            generation: self.work.generation(),
            id: running.id,
            dir: running.dir.clone(),
            port: running.server.addr.port(),
            app: self.app.clone(),
            refused_recheck: self.refused_recheck,
            shown: self.status.problem.clone(),
        };
        self.checking = true;
        self.submit(Job::Check(check), host);
    }

    /// A check that failed is shown as [`LinkProblem::Publish`] until a later one publishes the file.
    fn checked(&mut self, result: Result<(), String>) {
        self.checking = false;
        match result {
            Ok(()) if matches!(self.status.problem, Some(LinkProblem::Publish(_))) => self.status.problem = self.noted.clone(),
            Ok(()) => {}
            Err(error) => {
                let problem = LinkProblem::Publish(error);
                if self.status.problem.as_ref() != Some(&problem) {
                    log::warn!("{problem}");
                    self.status.problem = Some(problem);
                }
            }
        }
    }

    /// Where the link stands.
    pub fn status(&self) -> &AgentLinkStatus {
        &self.status
    }

    /// The app reports what it could not apply (a folder it could not use); shown until the next
    /// change of the settings. A start or a check that fails meanwhile shows its own problem until
    /// one succeeds.
    pub fn note(&mut self, problem: LinkProblem) {
        self.status.starting = false;
        self.noted = Some(problem.clone());
        self.status.problem = Some(problem);
    }
}

impl Drop for AgentLink {
    fn drop(&mut self) {
        self.cancel();
        self.stop();
        // The file must be gone when the app has closed: dropping the queue would drop its removal. The queue
        // finishes its waiting work on the thread that asks, so that is a thread this one can stop waiting for. The
        // removal is then not lost: the run that is stuck takes it from `Work` when the folder answers again.
        let Some(queue) = self.queue.take().filter(|queue| queue.counts().queued + queue.counts().running > 0) else { return };
        let (done, finished) = mpsc::channel();
        let closing = std::thread::Builder::new().name("agent-link-close".to_owned()).spawn(move || done.send(queue.finish(CLOSE_WAIT)));
        if closing.is_err() || finished.recv_timeout(CLOSE_WAIT) != Ok(true) {
            log::warn!("the agent connection's settings folder doesn't answer; its connection file may stay");
        }
    }
}

/// How long after `problem` ended a start the next one runs, with `retry` for a port that may come
/// free. `None`: only a change of the settings starts again.
fn retry_delay(problem: &LinkProblem, retry: Duration) -> Option<Duration> {
    match problem {
        LinkProblem::TokenFile(_) => None,
        LinkProblem::TokenFileTimeout(_) => Some(TOKEN_RETRY),
        _ => Some(retry),
    }
}

/// Records a token file's resolved path, size, modification time, permissions and contents.
/// On Windows it also records the owner and access control list. On macOS it records whether a
/// list is present. A read error counts as present, and recovery only caches stamps with no list.
/// `Debug` omits the token.
#[derive(Clone, PartialEq, Eq)]
struct TokenStamp {
    target: Option<std::path::PathBuf>,
    len: u64,
    modified: Option<std::time::SystemTime>,
    permissions: u32,
    /// Whether the file has an access control list, or one that can't be read.
    #[cfg(target_os = "macos")]
    listed: bool,
    /// The file's owner and access list.
    #[cfg(windows)]
    access: String,
    bytes: Vec<u8>,
}

impl fmt::Debug for TokenStamp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TokenStamp")
            .field("len", &self.len)
            .field("modified", &self.modified)
            .field("permissions", &self.permissions)
            .finish_non_exhaustive()
    }
}

/// The largest token file [`token_stamp`] reads, as a client reads one.
const TOKEN_STAMP_MAX_BYTES: u64 = 4096;

/// The stamp of the regular file at `path` of at most 4 KiB, or `None`. A symbolic link is followed,
/// as [`security::read_token_file`] follows it, so a refused link target keeps its refusal too.
fn token_stamp(path: &Path) -> Option<TokenStamp> {
    use std::io::Read;
    // Before opening: opening a FIFO for reading blocks until something writes to it.
    if !std::fs::metadata(path).ok()?.is_file() {
        return None;
    }
    // A link must resolve, so a link pointed at another file changes the stamp; a regular file keeps
    // its stamp even where its parent folders cannot be queried.
    let target = std::fs::canonicalize(path).ok();
    if target.is_none() && std::fs::symlink_metadata(path).ok()?.is_symlink() {
        return None;
    }
    let file = std::fs::File::open(path).ok()?;
    let meta = file.metadata().ok().filter(|meta| meta.is_file() && meta.len() <= TOKEN_STAMP_MAX_BYTES)?;
    #[cfg(target_os = "macos")]
    let listed = craft_platform::owner_only::has_access_list(target.as_deref().unwrap_or(path)).unwrap_or(true);
    #[cfg(windows)]
    let access = craft_platform::owner_only::sddl_of_file(&file).ok()?;
    let mut bytes = Vec::new();
    file.take(TOKEN_STAMP_MAX_BYTES + 1).read_to_end(&mut bytes).ok()?;
    if bytes.len() as u64 > TOKEN_STAMP_MAX_BYTES {
        return None;
    }
    #[cfg(unix)]
    let permissions = std::os::unix::fs::MetadataExt::mode(&meta);
    #[cfg(windows)]
    let permissions = std::os::windows::fs::MetadataExt::file_attributes(&meta);
    #[cfg(not(any(unix, windows)))]
    let permissions = u32::from(meta.permissions().readonly());
    Some(TokenStamp {
        target,
        len: meta.len(),
        modified: meta.modified().ok(),
        permissions,
        #[cfg(target_os = "macos")]
        listed,
        #[cfg(windows)]
        access,
        bytes,
    })
}

/// Runs `check` on the token file at `path` and returns its result with the file's stamp. The
/// stamp is `None` when the file changed while the check ran (a mode widened from `0600` to
/// `0644`, new contents, an access control list that the check removed on macOS), on Unix when the
/// stamp's mode is open to group or others, and on macOS when the file has an access control list,
/// so the next recovery checks the file again. A file that `check` itself created has no stamp
/// before the check, and its stamp is the one read after it.
fn stamped<T>(path: &Path, check: impl FnOnce() -> T) -> (T, Option<TokenStamp>) {
    let before = token_stamp(path);
    let result = check();
    let after = token_stamp(path).filter(|after| before.as_ref().is_none_or(|before| before == after));
    #[cfg(unix)]
    let after = after.filter(|after| after.permissions & 0o077 == 0);
    #[cfg(target_os = "macos")]
    let after = after.filter(|after| !after.listed);
    (result, after)
}

/// Reads and checks `token_file` as a client reads it (a regular file of at most 4 KiB holding a
/// valid token, open to its owner only) and compares the token with `expected`.
fn check_token(token_file: &Path, expected: &str) -> Result<(), String> {
    let token = security::read_token_file(token_file).map_err(|e| e.to_string())?;
    if token.to_ascii_lowercase() != expected {
        return Err("the token file no longer matches the running server".into());
    }
    Ok(())
}

/// The token in `token_file`, created when missing. A regular file the check refuses (one an
/// older app wrote with its folder's access list on Windows, open to Administrators, or a damaged
/// token) is replaced with a new token, once: the token is only this link's secret, and a client
/// reads the new one from the file. Kept, its refusal would keep agents out until someone deleted
/// the file. Anything else in the way (a folder, a link) is reported, not removed. When the file was
/// missing and could not be made, one that is there now is another process's: it is read once and not removed. When that
/// process made it first and it can't be used yet, a later start tries again. `awaited` says so to that start: a file
/// that it still can't read stays too, and it is read again later, also when the folder can't be searched meanwhile. One
/// that it can read and refuses is replaced. The wait ends when the file is gone and can't be made.
fn fresh_token(token_file: &Path, awaited: &mut bool) -> Result<String, LinkProblem> {
    fresh_token_with(token_file, awaited, || security::server_token_classified(token_file))
}

fn token_problem(error: security::TokenFileError) -> LinkProblem {
    if error.kind == Some(std::io::ErrorKind::TimedOut) {
        LinkProblem::TokenFileTimeout(error.error.to_string())
    } else {
        LinkProblem::TokenFile(error.error.to_string())
    }
}

fn fresh_token_with(
    token_file: &Path,
    awaited: &mut bool,
    mut read: impl FnMut() -> Result<String, security::TokenFileError>,
) -> Result<String, LinkProblem> {
    let error = match read() {
        Ok(token) => {
            *awaited = false;
            return Ok(token);
        }
        Err(error) => error,
    };
    let creating = error.creating;
    // Contents that are read and refused have no kind. A create also fails while the folder can't be searched, so only a
    // file that is known to be gone ends the wait then.
    let is_gone = || std::fs::symlink_metadata(token_file).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound);
    let still_unreadable = *awaited && error.kind.is_some() && !(creating && is_gone());
    let another_was_first = error.lost_create || still_unreadable;
    *awaited = another_was_first;
    let problem = token_problem(error);
    // A slow check says nothing about whether the token is usable. Do not replace it or run
    // another potentially blocking check immediately; the link schedules a later retry.
    if matches!(problem, LinkProblem::TokenFileTimeout(_)) {
        return Err(problem);
    }
    match std::fs::symlink_metadata(token_file) {
        Ok(meta) if meta.is_file() => {}
        Err(_) if still_unreadable => return Err(later(problem)),
        _ => return Err(problem),
    }
    if !creating && !still_unreadable {
        log::warn!("{problem}; writing a new token file");
        std::fs::remove_file(token_file).map_err(|e| LinkProblem::TokenFile(format!("{}: {e}", token_file.display())))?;
    }
    // The file can go, or another process can make it, between the two reads. So the second one says too whether there is
    // a file to wait for.
    let error = match read() {
        Ok(token) => {
            *awaited = false;
            return Ok(token);
        }
        Err(error) => error,
    };
    *awaited = error.lost_create || another_was_first && !(error.creating && is_gone());
    let problem = token_problem(error);
    Err(if *awaited { later(problem) } else { problem })
}

/// `problem` with a token file that another process can still be writing, so that a later start reads it.
fn later(problem: LinkProblem) -> LinkProblem {
    match problem {
        LinkProblem::TokenFile(error) => LinkProblem::TokenFileTimeout(error),
        problem => problem,
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use craft_ui::testing::trial;

    use super::*;
    use crate::agents::TOKEN_FILE;

    fn token_error(kind: std::io::ErrorKind) -> security::TokenFileError {
        security::TokenFileError {
            error: security::AutomationError::Io("token check failed".into()),
            kind: Some(kind),
            creating: false,
            lost_create: false,
        }
    }

    #[trial]
    fn a_token_timeout_schedules_a_later_retry_without_trusting_the_token() {
        let mut link = AgentLink::new(None, "test");
        let host = WindowHost::of(&egui::Context::default());
        let mut update = LinkUpdate::default();
        let ended = motion::now();
        link.started(Err(token_problem(token_error(std::io::ErrorKind::TimedOut))), ended, &host, &mut update);
        assert!(matches!(link.status.problem, Some(LinkProblem::TokenFileTimeout(_))));
        assert!(link.retry_at.is_some_and(|at| at > ended + RETRY), "slow token checks run less often than port retries");
        assert!(link.running.is_none() && update.requests.is_none());
    }

    #[trial]
    fn a_permanent_token_failure_still_schedules_no_retry() {
        let mut link = AgentLink::new(None, "test");
        let host = WindowHost::of(&egui::Context::default());
        let mut update = LinkUpdate::default();
        link.started(Err(token_problem(token_error(std::io::ErrorKind::PermissionDenied))), motion::now(), &host, &mut update);
        assert!(matches!(link.status.problem, Some(LinkProblem::TokenFile(_))));
        assert!(link.retry_at.is_none());
        assert!(link.running.is_none() && update.requests.is_none());
    }

    #[trial]
    fn a_timeout_does_not_replace_a_token_file_or_retry_it_immediately() {
        let (_dir, path) = token_file();
        let calls = std::cell::Cell::new(0);
        let result = fresh_token_with(&path, &mut false, || {
            calls.set(calls.get() + 1);
            Err(token_error(std::io::ErrorKind::TimedOut))
        });
        assert_eq!(calls.get(), 1, "a slow owner-only check waits for the scheduled retry");
        assert!(matches!(result, Err(LinkProblem::TokenFileTimeout(_))));
        assert_eq!(std::fs::read(&path).expect("the token was not removed"), b"first\n");
    }

    /// The file at the path is the one another process made while this create failed.
    #[trial]
    fn a_failed_create_does_not_remove_another_processs_token_file() {
        let (_dir, path) = token_file();
        let failed = || security::TokenFileError { creating: true, ..token_error(std::io::ErrorKind::PermissionDenied) };
        let mut answers = vec![Ok("first".to_owned()), Err(failed())];
        let result = fresh_token_with(&path, &mut false, || answers.pop().expect("two reads"));
        assert!(matches!(result.as_deref(), Ok("first")), "the token of the other process is used");
        assert_eq!(std::fs::read(&path).expect("the token was not removed"), b"first\n");
        let mut calls = 0;
        let result = fresh_token_with(&path, &mut false, || {
            calls += 1;
            Err(failed())
        });
        assert!(matches!(result, Err(LinkProblem::TokenFile(_))));
        assert_eq!(calls, 2);
        assert_eq!(std::fs::read(&path).expect("the token was not removed"), b"first\n");
    }

    /// Without the retry the link would stay stopped although the other process finishes its token. The file can
    /// also be one that can't be opened yet, and the first read then gives another kind than the create.
    #[trial]
    fn an_unfinished_token_file_of_another_process_is_read_again_later() {
        let (_dir, path) = token_file();
        std::fs::write(&path, b"").expect("an empty file");
        for kind in [std::io::ErrorKind::AlreadyExists, std::io::ErrorKind::PermissionDenied] {
            let first = security::TokenFileError { creating: true, lost_create: true, ..token_error(kind) };
            let refused = security::TokenFileError { kind: None, ..token_error(std::io::ErrorKind::Other) };
            let mut answers = vec![refused, first];
            let problem = fresh_token_with(&path, &mut false, || Err(answers.pop().expect("two reads"))).expect_err("no token yet");
            assert_eq!(retry_delay(&problem, RETRY), Some(TOKEN_RETRY), "{kind:?}");
            assert_eq!(answers.len(), 0, "{kind:?}");
            assert_eq!(std::fs::read(&path).expect("the file was not removed"), b"", "{kind:?}");
        }
    }

    /// The later start finds the file there, so it no longer loses a create. It still leaves a file that it can't read,
    /// takes its token once it can, and replaces only contents that it has read and refused.
    #[trial]
    fn a_later_start_does_not_remove_an_unreadable_token_file_of_another_process() {
        let (_dir, path) = token_file();
        let unreadable = || token_error(std::io::ErrorKind::PermissionDenied);
        let mut awaited = false;
        let lost = || security::TokenFileError { creating: true, lost_create: true, ..unreadable() };
        fresh_token_with(&path, &mut awaited, || Err(lost())).expect_err("no token yet");
        assert!(awaited);
        for _ in 0..2 {
            let problem = fresh_token_with(&path, &mut awaited, || Err(unreadable())).expect_err("no token yet");
            assert_eq!(retry_delay(&problem, RETRY), Some(TOKEN_RETRY));
            assert_eq!(std::fs::read(&path).expect("the file was not removed"), b"first\n");
        }
        assert_eq!(fresh_token_with(&path, &mut awaited, || Ok("first".to_owned())).ok().as_deref(), Some("first"));
        assert!(!awaited);

        awaited = true;
        let mut answers = vec![Ok("new".to_owned()), Err(security::TokenFileError { kind: None, ..unreadable() })];
        let token = fresh_token_with(&path, &mut awaited, || answers.pop().expect("two reads"));
        assert_eq!(token.ok().as_deref(), Some("new"));
        assert!(!awaited && !path.exists(), "the refused file is removed");
    }

    /// A create that fails while nothing tells whether the awaited file is there does not end the wait. A folder that is
    /// a file for a while stands for one whose search permission is taken away, which would not stop an administrator.
    #[cfg(unix)]
    #[trial]
    fn an_awaited_token_file_is_read_again_after_its_folder_was_closed() {
        let (dir, _) = token_file();
        let folder = dir.path().join("settings");
        let path = folder.join(TOKEN_FILE);
        std::fs::write(&folder, b"").expect("a file at the folder's name");
        let mut awaited = true;
        for _ in 0..2 {
            let problem = fresh_token(&path, &mut awaited).expect_err("no token yet");
            assert_eq!((retry_delay(&problem, RETRY), awaited), (Some(TOKEN_RETRY), true), "{problem:?}");
        }

        std::fs::remove_file(&folder).expect("the file goes");
        std::fs::create_dir(&folder).expect("the folder is back");
        let token = security::generate_token().expect("a token");
        std::fs::write(&path, &token).expect("the token of the other process");
        std::fs::set_permissions(&path, std::os::unix::fs::PermissionsExt::from_mode(0o600)).expect("owner only");
        assert_eq!(fresh_token(&path, &mut awaited).ok(), Some(token));
        assert!(!awaited);
    }

    /// An awaited file that is gone is made by the next start. When that fails too, nothing is left to wait for.
    #[trial]
    fn an_awaited_token_file_that_is_gone_is_made_again() {
        let (_dir, path) = token_file();
        std::fs::remove_file(&path).expect("the other process removes its file");
        let failed = |creating| security::TokenFileError { creating, ..token_error(std::io::ErrorKind::PermissionDenied) };
        let mut awaited = true;
        let problem = fresh_token_with(&path, &mut awaited, || Err(failed(false))).expect_err("no token yet");
        assert_eq!((retry_delay(&problem, RETRY), awaited), (Some(TOKEN_RETRY), true), "the read failed before the file went");
        let problem = fresh_token_with(&path, &mut awaited, || Err(failed(true))).expect_err("no token yet");
        assert_eq!((retry_delay(&problem, RETRY), awaited), (None, false), "the create failed");
    }

    /// The file goes between the two reads, and the second one can't make it. Nothing is left to wait for.
    #[trial]
    fn an_awaited_token_file_that_goes_before_the_second_read_ends_the_wait() {
        let (_dir, path) = token_file();
        let mut awaited = true;
        let mut calls = 0;
        let problem = fresh_token_with(&path, &mut awaited, || {
            calls += 1;
            if calls == 2 {
                std::fs::remove_file(&path).expect("the other process removes its file");
            }
            Err(security::TokenFileError { creating: calls == 2, ..token_error(std::io::ErrorKind::PermissionDenied) })
        });
        let problem = problem.expect_err("no token");
        assert_eq!((retry_delay(&problem, RETRY), awaited, calls), (None, false, 2), "{problem:?}");
    }

    /// Another process makes the file after the first read, and it can't be read yet: after a create that failed, and
    /// after a refused file was removed.
    #[trial]
    fn a_token_file_made_by_another_process_before_the_second_read_is_awaited() {
        for (creating, kind) in [(true, Some(std::io::ErrorKind::PermissionDenied)), (false, None)] {
            let (_dir, path) = token_file();
            let refused = |creating, lost_create, kind| security::TokenFileError {
                creating,
                lost_create,
                kind,
                ..token_error(std::io::ErrorKind::PermissionDenied)
            };
            let mut answers = vec![refused(true, true, Some(std::io::ErrorKind::AlreadyExists)), refused(creating, false, kind)];
            let mut awaited = false;
            let problem = fresh_token_with(&path, &mut awaited, || Err(answers.pop().expect("two reads"))).expect_err("no token yet");
            assert_eq!((retry_delay(&problem, RETRY), awaited), (Some(TOKEN_RETRY), true), "creating: {creating}: {problem:?}");
            assert_eq!(answers.len(), 0, "creating: {creating}");
        }
    }

    fn token_file() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::Builder::new().prefix("craft-agents-stamp-").tempdir().expect("a temp dir");
        let path = dir.path().join(TOKEN_FILE);
        std::fs::write(&path, "first\n").expect("token file");
        #[cfg(unix)]
        std::fs::set_permissions(&path, std::os::unix::fs::PermissionsExt::from_mode(0o600)).expect("owner only");
        (dir, path)
    }

    #[trial]
    fn a_file_unchanged_by_the_check_keeps_its_stamp() {
        let (_dir, path) = token_file();
        let ((), stamp) = stamped(&path, || ());
        assert_eq!(stamp.expect("a stamp").bytes, b"first\n");
    }

    #[trial]
    fn a_stamp_does_not_print_the_token() {
        let (_dir, path) = token_file();
        assert!(!format!("{:?}", token_stamp(&path).expect("a stamp")).contains("first"), "the contents are the token");
    }

    #[trial]
    fn a_file_rewritten_during_the_check_has_no_stamp() {
        let (_dir, path) = token_file();
        let ((), stamp) = stamped(&path, || std::fs::write(&path, "second\n").expect("rewrite"));
        assert_eq!(stamp, None, "the state the check read is not the state stamped");
    }

    #[cfg(target_os = "macos")]
    #[trial]
    fn a_file_with_an_access_control_list_has_no_stamp_after_the_check() {
        let dir = tempfile::Builder::new().prefix("craft-agents-stamp-list-").tempdir().expect("a temp dir");
        craft_testkit::temp::share_new_entries(dir.path()).expect("chmod");
        let path = dir.path().join(TOKEN_FILE);
        std::fs::write(&path, "first\n").expect("token file");
        std::fs::set_permissions(&path, std::os::unix::fs::PermissionsExt::from_mode(0o600)).expect("owner only");
        let listed = token_stamp(&path).expect("a stamp");
        assert_eq!(stamped(&path, || ()).1, None, "a file with a list is never remembered as checked");
        let ((), removed) = stamped(&path, || craft_platform::owner_only::remove_access_list(&path).expect("removed"));
        assert_eq!(removed, None, "the check changed the file");
        assert_ne!(stamped(&path, || ()).1.expect("a stamp"), listed);
    }

    #[cfg(unix)]
    #[trial]
    fn a_mode_widened_during_the_check_has_no_stamp() {
        let (_dir, path) = token_file();
        let widen = || std::fs::set_permissions(&path, std::os::unix::fs::PermissionsExt::from_mode(0o644)).expect("chmod");
        let ((), stamp) = stamped(&path, widen);
        assert_eq!(stamp, None, "a 0644 file is never remembered as checked");
    }
}
