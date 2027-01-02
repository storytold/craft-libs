//! The link's file work: starting the server with the token in the settings folder, publishing the
//! connection file, checking it and removing it. [`Work`] runs the jobs one at a time, in the order
//! the link asked for them, as the job of a [`craft_host::queue::JobQueue`] with one lane.

use std::collections::{BTreeMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use craft_ui::runtime::motion;
use craft_ui::runtime::windows::WindowHost;

use super::{LinkProblem, TokenStamp, check_token, fresh_token, retry_delay, stamped, token_stamp};
use crate::agents::{
    Connection, TOKEN_FILE, publish_connection_if_absent, read_connection, remove_connection, replace_unreadable_connection, write_connection,
};
use crate::control::{ConnectionId, ControlRequest};
use crate::server::{self, Listening, ServeOptions, ServerLimits};

/// [`WindowHost::repaint_in`]'s seconds for a frame now.
const NOW: f64 = -1.0;

/// The last server of this process that wrote the connection file of each settings folder, by
/// [`Started::id`]. A folder's lock is held while a start uses its files, and while its connection
/// file is written again or removed: two links that share a folder work on it one after the other.
static PUBLISHERS: Mutex<BTreeMap<PathBuf, Arc<Mutex<u64>>>> = Mutex::new(BTreeMap::new());

/// The last [`Started::id`] given out.
static LAST_ID: AtomicU64 = AtomicU64::new(0);

/// `dir`'s entry in [`PUBLISHERS`], the same one for every path that leads to the folder; 0 when no
/// server of this process has published there.
fn publisher(dir: &Path) -> Arc<Mutex<u64>> {
    let folder = std::fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
    Arc::clone(lock(&PUBLISHERS).entry(folder).or_default())
}

/// A server that listens, for the link to take once it is published.
pub(super) struct Started {
    /// Names the server in this process: another one can get the same port after it stops.
    pub(super) id: u64,
    pub(super) server: Listening,
    pub(super) requests: Receiver<ControlRequest>,
    pub(super) dir: PathBuf,
    /// The `controlPort` setting it was started for (0 is any).
    pub(super) port_pref: u32,
}

/// One piece of file work.
pub(super) enum Job {
    /// Read or make the token, listen, publish.
    Start(Start),
    /// Publish the running server again when its connection file is gone.
    Check(Check),
    /// Remove the connection file in `dir` when it still names the server `id` on `port`.
    Remove { id: u64, dir: PathBuf, port: u16 },
}

/// What a start needs.
pub(super) struct Start {
    pub(super) generation: u64,
    pub(super) dir: PathBuf,
    pub(super) port: u16,
    pub(super) port_pref: u32,
    pub(super) app: String,
    /// Read the token file even when a failed start kept its token: the settings changed.
    pub(super) fresh: bool,
    pub(super) retry: Duration,
    /// The problem the status shows, so the same failure again asks for no frame now.
    pub(super) shown: Option<LinkProblem>,
    pub(super) limits: ServerLimits,
    /// Where the server reports an ended connection.
    pub(super) disconnected: Option<Sender<ConnectionId>>,
    pub(super) host: WindowHost,
}

/// What a check of the running server's connection file needs.
pub(super) struct Check {
    pub(super) generation: u64,
    /// The running server's [`Started::id`].
    pub(super) id: u64,
    pub(super) dir: PathBuf,
    pub(super) port: u16,
    pub(super) app: String,
    pub(super) refused_recheck: Duration,
    /// The problem the status shows, so the same result again asks for no frame.
    pub(super) shown: Option<LinkProblem>,
}

/// How a job ended. A result of an earlier generation is dropped.
pub(super) struct Report {
    pub(super) generation: u64,
    pub(super) ended: Instant,
    pub(super) outcome: Outcome,
}

pub(super) enum Outcome {
    /// `Ok`: the published server waits in [`Work::take_started`].
    Start(Result<(), LinkProblem>),
    Check(Result<(), String>),
}

/// What the jobs remember of the token file between runs.
#[derive(Default)]
struct Files {
    /// The token a failed start already read and checked, for its retries with the same settings;
    /// cleared once a start succeeds or the settings change.
    checked_token: Option<String>,
    /// Whether the last start found a token file that another process made first and could not use it yet
    /// (see [`fresh_token`]); cleared when the settings change.
    awaited_token: bool,
    /// The token the server of the last successful start answers to.
    serving: String,
    /// The token file as the last check that accepted it found it. Recovery ([`Work::check`])
    /// checks the file's permissions again only when its size, time, mode or attributes, access
    /// list, or contents differ.
    token_verified: Option<TokenStamp>,
    /// The token file as the last recovery check that refused it found it, the refusal, and when
    /// that check ran; recovery checks that unchanged file again after `Check::refused_recheck`. Kept apart
    /// from [`Self::token_verified`], so a refused file is never published. On Unix a file open to
    /// group or others has no stamp, nor has one with an access control list on macOS (see
    /// [`stamped`]), so recovery checks it at each retry; that check starts no process. A check that
    /// failed for a passing reason (another program had the file open) holds the refusal for at most
    /// that time as well.
    token_refused: Option<(TokenStamp, String, Instant)>,
    /// How many times recovery checked the token file's permissions, for tests.
    token_checks: u32,
}

/// The server a start made, from the moment it listens until the link takes it, under the generation
/// the link is at.
#[derive(Default)]
struct Handover {
    generation: u64,
    started: Option<Started>,
}

/// The jobs waiting to run and what they share with the link. No lock the link takes is held during
/// file work.
#[derive(Default)]
pub(super) struct Work {
    pending: Mutex<VecDeque<Job>>,
    handover: Mutex<Handover>,
    /// When the results of each run need a frame, in [`WindowHost::repaint_in`]'s seconds, for the
    /// wakes that have not come yet, oldest first. The queue wakes once per run, after the link can
    /// take its result, but a wake can come after the next run has ended: with one entry for each
    /// run, no wake asks for the frame of a result the link can't take yet.
    frames: Mutex<VecDeque<Option<f64>>>,
    /// The settings changed while a start was under way that they leave alone. If it fails, the next one runs at once and
    /// as for new settings.
    changed_meanwhile: AtomicBool,
    /// Held for a whole run.
    files: Mutex<Files>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

impl Work {
    /// Adds `job` behind the waiting ones. The link then submits a [`Self::run`].
    pub(super) fn push(&self, job: Job) {
        lock(&self.pending).push_back(job);
    }

    /// The link's generation: what it started since its last [`Self::cancel`].
    pub(super) fn generation(&self) -> u64 {
        lock(&self.handover).generation
    }

    /// Starts a new generation: results of the last one no longer count. Returns the server of a
    /// start whose result the link had not taken, for the link to take down.
    pub(super) fn cancel(&self) -> Option<Started> {
        let mut handover = lock(&self.handover);
        handover.generation += 1;
        handover.started.take()
    }

    /// The server of a start that succeeded.
    pub(super) fn take_started(&self) -> Option<Started> {
        lock(&self.handover).started.take()
    }

    /// When the results of the oldest run without a wake need a frame; `None` when they change
    /// nothing shown. Each wake calls it once. After [`Self::set_changed_meanwhile`] that is now: a start that failed as
    /// the last one did is followed by another one at once.
    pub(super) fn take_frame(&self) -> Option<f64> {
        let frame = lock(&self.frames).pop_front().flatten();
        if self.is_changed_meanwhile() { Some(NOW) } else { frame }
    }

    /// Notes that the settings changed during a start. The link takes in the results that are there right after, so none
    /// is left whose wake came too early to know.
    pub(super) fn set_changed_meanwhile(&self) {
        self.changed_meanwhile.store(true, Ordering::SeqCst);
    }

    pub(super) fn is_changed_meanwhile(&self) -> bool {
        self.changed_meanwhile.load(Ordering::SeqCst)
    }

    /// Whether the settings changed during a start, once.
    pub(super) fn take_changed_meanwhile(&self) -> bool {
        self.changed_meanwhile.swap(false, Ordering::SeqCst)
    }

    /// How many times recovery checked the token file's permissions.
    pub(super) fn token_checks(&self) -> u32 {
        lock(&self.files).token_checks
    }

    /// Runs the waiting jobs, oldest first, until none waits.
    pub(super) fn run(&self) -> Vec<Report> {
        let mut files = lock(&self.files);
        let mut reports = Vec::new();
        let mut soonest: Option<f64> = None;
        loop {
            let job = lock(&self.pending).pop_front();
            let (generation, outcome, frame) = match job {
                None => {
                    lock(&self.frames).push_back(soonest);
                    return reports;
                }
                Some(Job::Remove { id, dir, port }) => {
                    remove_published(id, &dir, port);
                    continue;
                }
                Some(Job::Start(start)) => {
                    let (generation, retry, shown) = (start.generation, start.retry, start.shown.clone());
                    let Some(result) = self.start(&mut files, start) else { continue };
                    let frame = match &result {
                        Err(problem) if shown.as_ref() == Some(problem) => retry_delay(problem, retry).map(|delay| delay.as_secs_f64()),
                        _ => Some(NOW),
                    };
                    (generation, Outcome::Start(result), frame)
                }
                Some(Job::Check(check)) => {
                    let Some(result) = self.check(&mut files, &check) else { continue };
                    let changed = match (&result, &check.shown) {
                        (Ok(()), Some(LinkProblem::Publish(_))) => true,
                        (Ok(()), _) => false,
                        (Err(error), Some(LinkProblem::Publish(shown))) => error != shown,
                        (Err(_), _) => true,
                    };
                    (check.generation, Outcome::Check(result), changed.then_some(NOW))
                }
            };
            if let Some(seconds) = frame {
                soonest = Some(soonest.map_or(seconds, |soonest| soonest.min(seconds)));
            }
            reports.push(Report { generation, ended: motion::now(), outcome });
        }
    }

    fn is_stale(&self, generation: u64) -> bool {
        self.generation() != generation
    }

    /// Starts a server with `listen` and hands it to the link. A [`Self::cancel`] waits meanwhile, so it
    /// returns the server or comes before any listens. `None`: the link is past `generation`, and `listen` did not run.
    fn hand_over<E>(&self, generation: u64, listen: impl FnOnce() -> Result<Started, E>) -> Option<Result<(), E>> {
        let mut handover = lock(&self.handover);
        if handover.generation != generation {
            return None;
        }
        Some(listen().map(|started| handover.started = Some(started)))
    }

    /// Takes the server back from the link and has `stop` stop it. A [`Self::cancel`] waits meanwhile, so
    /// the port is free when it returns nothing.
    fn withdraw(&self, stop: impl FnOnce(Started)) {
        let mut handover = lock(&self.handover);
        if let Some(started) = handover.started.take() {
            stop(started);
        }
    }

    /// The token from the settings folder (created `0600` when missing), the server, then the
    /// connection file. Any failure leaves nothing running. A retry of a failed start reuses the
    /// token that start checked ([`Files::checked_token`]). The token file is the link's own, so one
    /// refused as it is gets a new token (see [`fresh_token`]). `None`: the link no longer wants it.
    /// The link has then stopped the server and asked for its connection file's removal, or no
    /// server ever listened.
    fn start(&self, files: &mut Files, start: Start) -> Option<Result<(), LinkProblem>> {
        let mut options = ServeOptions::from(start.limits);
        options.disconnected.clone_from(&start.disconnected);
        let listen = |port, token, host| server::listen_with(port, token, host, options);
        self.start_with(files, start, listen, write_connection, drop)
    }

    /// [`Self::start`] with `listen` in place of [`server::listen`], `write` in place of
    /// [`write_connection`], and `stop` to stop the server of a failed write.
    fn start_with(
        &self,
        files: &mut Files,
        start: Start,
        listen: impl FnOnce(u16, String, WindowHost) -> std::io::Result<(Receiver<ControlRequest>, Listening)>,
        write: impl FnOnce(&Path, &Connection) -> std::io::Result<()>,
        stop: impl FnOnce(Started),
    ) -> Option<Result<(), LinkProblem>> {
        let Start { generation, dir, port, port_pref, app, fresh, host, .. } = start;
        if self.is_stale(generation) {
            return None;
        }
        // Made first, so the folder has one entry; the token's write reports a folder that can't be made.
        let _ = std::fs::create_dir_all(&dir);
        let publisher = publisher(&dir);
        let mut last = lock(&publisher);
        // Another link may have held the folder until long after this start was dropped.
        if self.is_stale(generation) {
            return None;
        }
        if fresh {
            files.checked_token = None;
            files.awaited_token = false;
        }
        let token_file = dir.join(TOKEN_FILE);
        // A retry does not read the token file again, so recovery checks that file before trusting it.
        let (token, checked) = match files.checked_token.clone() {
            Some(token) => (token, None),
            None => match stamped(&token_file, || fresh_token(&token_file, &mut files.awaited_token)) {
                (Ok(token), stamp) => (token, stamp),
                (Err(problem), _) => return Some(Err(problem)),
            },
        };
        files.checked_token = Some(token.clone());
        let id = LAST_ID.fetch_add(1, Ordering::Relaxed) + 1;
        let mut bound = port;
        // The link holds the server while the file is written: a folder that doesn't answer must not keep the port of
        // a server the link stops. Reading the token can take long, and the link may want something else by now.
        let listening = self.hand_over(generation, || {
            let (requests, server) = listen(port, token.clone(), host)?;
            bound = server.addr.port();
            Ok::<_, std::io::Error>(Started { id, server, requests, dir: dir.clone(), port_pref })
        })?;
        if let Err(e) = listening {
            return Some(Err(LinkProblem::Listen { port, error: e.to_string() }));
        }
        let connection = Connection::new(bound, token_file, app);
        let written = write(&dir, &connection);
        // A write that failed may have put the file in place all the same.
        if written.is_ok() || names_port(&dir, bound) {
            *last = id;
        }
        if self.is_stale(generation) {
            return None;
        }
        if let Err(e) = written {
            self.withdraw(stop);
            if *last == id {
                remove_connection(&dir, std::process::id());
            }
            return Some(Err(LinkProblem::Publish(e.to_string())));
        }
        files.checked_token = None;
        files.token_refused = None;
        // A start that read the token file checked it; recovery checks it again only once it changes.
        files.token_verified = checked.filter(|stamp| String::from_utf8_lossy(&stamp.bytes).trim().to_ascii_lowercase() == token);
        files.serving = token;
        Some(Ok(()))
    }

    /// Writes the connection file again when it is missing while the server runs. `None`: the link
    /// no longer runs that server.
    fn check(&self, files: &mut Files, check: &Check) -> Option<Result<(), String>> {
        if self.is_stale(check.generation) {
            return None;
        }
        let published = match read_connection(&check.dir) {
            Ok(Some(_)) => Ok(()),
            Ok(None) => {
                let token_file = check.dir.join(TOKEN_FILE);
                files.verdict(&token_file, check.refused_recheck).map_err(std::io::Error::other).and_then(|()| {
                    let publisher = publisher(&check.dir);
                    let mut last = lock(&publisher);
                    // Reading the token file and the wait for the folder can take long; a server stopped meanwhile is
                    // not published.
                    if self.is_stale(check.generation) {
                        return Ok(());
                    }
                    let connection = Connection::new(check.port, token_file, check.app.clone());
                    let published = publish_connection_if_absent(&check.dir, &connection)?
                        // A file that does not read as a connection (another version, damaged) is replaced, and one
                        // that vanished is published again, without overwriting a connection published since.
                        || (read_connection(&check.dir)?.is_none() && replace_unreadable_connection(&check.dir, &connection)?);
                    if published {
                        *last = check.id;
                        log::info!("agent connection on 127.0.0.1:{} published again", check.port);
                    }
                    Ok(())
                })
            }
            Err(e) => Err(e),
        };
        Some(published.map_err(|e| e.to_string()))
    }
}

impl Files {
    /// Whether a client may be pointed at `token_file`: it holds the running server's token, open
    /// to its owner only.
    fn verdict(&mut self, token_file: &Path, refused_recheck: Duration) -> Result<(), String> {
        let now = motion::now();
        let found = token_stamp(token_file);
        let refused = self
            .token_refused
            .as_ref()
            .filter(|(stamp, _, at)| found.as_ref() == Some(stamp) && now.saturating_duration_since(*at) < refused_recheck);
        match (&found, &self.token_verified, refused) {
            (Some(found), Some(checked), _) if found == checked => Ok(()),
            // The same refused file: the refusal stands until the file changes or the recheck time passes.
            (_, _, Some((_, refusal, _))) => Err(refusal.clone()),
            _ => {
                self.token_checks += 1;
                let (verdict, stamp) = stamped(token_file, || check_token(token_file, &self.serving));
                // Recovery creates no file, so a stamp with nothing found before the check is not kept.
                // The stamp must also match the file found before the check: one that went and came back
                // during the check was not the file checked.
                let stamp = stamp.filter(|stamp| found.as_ref() == Some(stamp));
                self.token_verified = stamp.clone().filter(|_| verdict.is_ok());
                self.token_refused = match (&verdict, stamp) {
                    (Err(refusal), Some(stamp)) => Some((stamp, refusal.clone(), now)),
                    _ => None,
                };
                verdict
            }
        }
    }
}

/// Removes the connection file in `dir` when it still names this process's server `id` on `port`.
/// Another link in this process may have published its own server since: same pid, and the same port
/// when this server has freed it.
fn remove_published(id: u64, dir: &Path, port: u16) {
    let publisher = publisher(dir);
    let last = lock(&publisher);
    if *last == id && names_port(dir, port) {
        remove_connection(dir, std::process::id());
    }
}

/// Whether the connection file in `dir` names `port`.
fn names_port(dir: &Path, port: u16) -> bool {
    read_connection(dir).is_ok_and(|c| c.is_some_and(|c| c.port == port))
}

#[cfg(test)]
pub(crate) mod tests {
    use std::sync::TryLockError;

    use craft_testkit::port::ReservedPort;
    use craft_ui::testing::trial;

    use super::*;
    #[cfg(unix)]
    use crate::agents::{AgentLink, AgentSettings};

    /// A first start in `dir` on `port` (0 is any).
    fn start(work: &Work, dir: &Path, port: u16) -> Start {
        Start {
            generation: work.generation(),
            dir: dir.to_path_buf(),
            port,
            port_pref: u32::from(port),
            app: "x".to_owned(),
            fresh: true,
            retry: Duration::ZERO,
            shown: None,
            limits: ServerLimits::default(),
            disconnected: None,
            host: WindowHost::of(&egui::Context::default()),
        }
    }

    /// The wake of a run that comes only after the next run has ended leaves that run's frame to its own wake.
    #[trial]
    fn a_late_wake_leaves_the_next_runs_frame() {
        let dir = tempfile::tempdir().expect("a folder");
        let work = Work::default();
        work.push(Job::Remove { id: 0, dir: dir.path().to_path_buf(), port: 0 });
        work.run();
        work.push(Job::Start(start(&work, dir.path(), 0)));
        work.run();
        assert_eq!(work.take_frame(), None, "a removal needs no frame");
        assert_eq!(work.take_frame(), Some(NOW), "the server's frame was asked for too early");
    }

    /// A retry leaves the file of another process that it can't read yet. A change of the settings ends the wait, and the
    /// file is then replaced as any other that can't be used. Bytes that are not text can't be read as a token on Unix.
    #[cfg(unix)]
    #[trial]
    fn only_a_change_of_the_settings_replaces_an_awaited_token_file() {
        let dir = tempfile::tempdir().expect("a folder");
        let path = dir.path().join(TOKEN_FILE);
        std::fs::write(&path, [0xff, 0xfe]).expect("the file of another process");
        std::fs::set_permissions(&path, std::os::unix::fs::PermissionsExt::from_mode(0o600)).expect("owner only");
        let work = Work::default();
        let mut files = Files { awaited_token: true, ..Files::default() };
        for fresh in [false, true] {
            let start = Start { fresh, ..start(&work, dir.path(), 0) };
            let listen = |_, _, _| Err(std::io::Error::other("no server in this test"));
            let result = work.start_with(&mut files, start, listen, write_connection, drop);
            let waits = matches!(result, Some(Err(LinkProblem::TokenFileTimeout(_))));
            assert_eq!((waits, files.awaited_token), (!fresh, !fresh), "{result:?}");
            assert_eq!(std::fs::read(&path).expect("a token file") == [0xff, 0xfe], !fresh);
        }
    }

    /// A change of the settings during a retry does what one after it does. The port stays, so the retry goes on.
    #[cfg(unix)]
    #[trial]
    fn a_change_of_the_settings_during_a_retry_replaces_an_awaited_token_file() {
        for during in [true, false] {
            let dir = tempfile::tempdir().expect("a folder");
            let path = dir.path().join(TOKEN_FILE);
            std::fs::write(&path, [0xff, 0xfe]).expect("the file of another process");
            std::fs::set_permissions(&path, std::os::unix::fs::PermissionsExt::from_mode(0o600)).expect("owner only");
            let jobs = Arc::new(craft_host::ManualJobs::new());
            let mut link = AgentLink::new(Some(dir.path().to_path_buf()), "x").jobs(jobs.clone());
            let ctx = egui::Context::default();
            let frames_now = Arc::new(AtomicU64::new(0));
            let seen = frames_now.clone();
            ctx.set_repaint_observer(move |info| {
                if info.delay.is_zero() {
                    seen.fetch_add(1, Ordering::Relaxed);
                }
            });
            let host = WindowHost::of(&ctx);
            let mut wanted = AgentSettings::default();
            wanted.control_port = 0;
            // The last start lost its create to the other process, and its retry is due.
            lock(&link.work.files).awaited_token = true;
            link.applied = Some(Some(wanted.clone()));
            link.retry_at = Some(motion::now());
            link.sync(Some(&wanted), &host);
            jobs.run_all();
            link.sync(Some(&wanted), &host);
            assert!(matches!(link.status().problem, Some(LinkProblem::TokenFileTimeout(_))), "{:?}", link.status());
            assert_eq!(jobs.waiting(), 0, "the next retry comes later");
            if during {
                link.retry_at = Some(motion::now());
                link.sync(Some(&wanted), &host);
                assert_eq!(jobs.waiting(), 1);
            }
            wanted.read_root = "in".to_owned();
            link.sync(Some(&wanted), &host);
            if during {
                frames_now.store(0, Ordering::Relaxed);
                jobs.run_all();
                assert_ne!(frames_now.load(Ordering::Relaxed), 0, "nothing wakes an idle window for the next start");
                assert_eq!(std::fs::read(&path).expect("a token file"), [0xff, 0xfe], "the retry leaves the file");
                link.sync(Some(&wanted), &host);
            }
            assert_eq!(jobs.waiting(), 1, "no start for the new settings, during the retry: {during}");
            jobs.run_all();
            assert!(link.sync(Some(&wanted), &host).requests.is_some(), "during the retry: {during}, {:?}", link.status());
            assert_ne!(std::fs::read(&path).expect("a token file"), [0xff, 0xfe]);
        }
    }

    /// Turning agents off while a slow folder still takes the connection file stops the server at once: its port is
    /// free before the write ends, and the start reports nothing.
    #[trial]
    fn a_start_canceled_during_its_write_frees_the_port() {
        let dir = tempfile::tempdir().expect("a folder");
        let reserved = ReservedPort::new().expect("a port");
        let work = Work::default();
        let write = |dir: &Path, connection: &Connection| {
            let started = work.cancel().expect("the link can stop the server during the write");
            drop(started);
            assert_eq!(connection.port, reserved.port());
            reserved.listen().expect("the port is free during the write");
            write_connection(dir, connection)
        };
        let result = work.start_with(&mut Files::default(), start(&work, dir.path(), reserved.port()), server::listen, write, drop);
        assert!(result.is_none());
        assert!(work.take_started().is_none());
    }

    /// Whether a cancel would wait now.
    fn cancel_waits(work: &Work) -> bool {
        matches!(work.handover.try_lock(), Err(TryLockError::WouldBlock))
    }

    /// Turning agents off while a start takes its port waits until the link can stop that server.
    #[trial]
    fn a_cancel_waits_for_a_server_that_starts_to_listen() {
        let dir = tempfile::tempdir().expect("a folder");
        let reserved = ReservedPort::new().expect("a port");
        let work = Work::default();
        let listen = |port, token, host| {
            let listening = server::listen(port, token, host);
            assert!(cancel_waits(&work), "a cancel missed the server that listens");
            listening
        };
        let result = work.start_with(&mut Files::default(), start(&work, dir.path(), reserved.port()), listen, write_connection, drop);
        assert_eq!(result, Some(Ok(())));
        let port = work.cancel().expect("the cancel returns the server").server.addr.port();
        assert_eq!(port, reserved.port());
        reserved.listen().expect("the port is free after the cancel");
    }

    /// Turning agents off while a start whose write failed stops its server waits until the port is free.
    #[trial]
    fn a_cancel_waits_for_a_server_that_a_failed_write_stops() {
        let dir = tempfile::tempdir().expect("a folder");
        let work = Work::default();
        let mut stopped = false;
        let stop = |started: Started| {
            drop(started);
            assert!(cancel_waits(&work), "a cancel returned before the server stopped");
            stopped = true;
        };
        let write = |_: &Path, _: &Connection| Err(std::io::Error::other("the folder is full"));
        let result = work.start_with(&mut Files::default(), start(&work, dir.path(), 0), server::listen, write, stop);
        assert_eq!(result, Some(Err(LinkProblem::Publish("the folder is full".to_owned()))));
        assert!(stopped, "the failed write left the server running");
        assert!(work.cancel().is_none());
    }
}
