//! One bounded run of a child process, shared by the modules that start programs.
//!
//! [`run`] starts a [`Command`] with standard input connected to nothing and reads standard output
//! and standard error at the same time, each on its own thread, under [`RunLimits`]. When a stream
//! passes `max_output_bytes`, when `timeout` passes, or when reading fails, the child is killed and
//! reaped before the error returns, and `run` waits up to 2 seconds for the pipe readers to finish.
//! A process that outlives the kill and holds an output pipe keeps that pipe's reader blocked until
//! it exits. A run reserves two of the process's 64 reader slots before starting the program.
//! It waits for slots held by active runs, up to its timeout. If readers left after cleanup
//! prevent a reservation, it fails with [`RunError::Read`] without starting the program.
//!
//! On Unix the child leads its own process group, and the whole group is killed, so a process it
//! started that still holds the output pipes ends too. Where the runner can see the child's exit
//! without reaping it (with `waitid`; not on OpenBSD, Redox, Cygwin or Fuchsia, and not where a
//! sandbox refuses `waitid`), this also holds when that exit is first seen after the deadline. On
//! ESP-IDF, Horizon and Vita the standard library cannot start a process, so every run fails with
//! [`RunError::Start`]. A successful run waits for the child alone and leaves the other members of its group running. On Windows the child and its descendants run in
//! a Job Object: a failed run terminates the job, and every run closes it when `run` returns,
//! which ends any process still in it. A successful run waits for the child alone, not for every
//! process in the job.

use std::fmt;
use std::io::{self, Read};
use std::process::{ChildStderr, ChildStdout, Command, ExitStatus, Output, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

#[cfg(not(windows))]
type Child = std::process::Child;
#[cfg(windows)]
type Child = Box<dyn process_wrap::std::ChildWrapper>;

/// Limits for one run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct RunLimits {
    /// The most bytes the child may write to standard output, and separately to standard error.
    pub(crate) max_output_bytes: usize,
    /// How long to wait for reader slots, and how long the child may run from its start.
    /// `None` waits without a limit.
    pub(crate) timeout: Option<Duration>,
}

/// One of a child's output streams.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stream {
    /// The child's standard output.
    Stdout,
    /// The child's standard error.
    Stderr,
}

impl fmt::Display for Stream {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Stdout => "stdout",
            Self::Stderr => "stderr",
        })
    }
}

/// Why a run failed. A child that was started has been killed and reaped.
#[derive(Debug)]
pub(crate) enum RunError {
    /// The timeout is too long to add to the current time. Nothing was started.
    InvalidTimeout(Duration),
    /// The program could not be started.
    Start(io::Error),
    /// Waiting for slots timed out, the child ran past the timeout, or its exit was seen too late.
    Timeout(Duration),
    /// `stream` passed `limit` bytes.
    OutputLimit { stream: Stream, limit: usize },
    /// Reserving slots, reading a stream, starting a reader thread or waiting for the child failed.
    Read(io::Error),
}

impl fmt::Display for RunError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidTimeout(timeout) => write!(f, "a timeout of {timeout:?} is too long to set a deadline"),
            Self::Start(source) => write!(f, "could not start the program: {source}"),
            Self::Timeout(timeout) => write!(f, "the run did not finish within {timeout:?}"),
            Self::OutputLimit { stream, limit } => write!(f, "the child wrote more than {limit} bytes to {stream} and was killed"),
            Self::Read(source) => write!(f, "could not read the child's output or exit status: {source}"),
        }
    }
}

impl std::error::Error for RunError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Start(source) | Self::Read(source) => Some(source),
            _ => None,
        }
    }
}

/// What a test can observe about one run.
#[derive(Debug, Default)]
pub(crate) struct Observed {
    /// The child's process id.
    pub(crate) pid: Option<u32>,
    /// Whether every pending pipe reader finished before a failed run returned.
    pub(crate) pipes_closed: bool,
}

/// How long a failed run waits for its pipe readers to finish after the child is killed.
const PIPE_GRACE: Duration = Duration::from_secs(2);

enum ReadFail {
    /// The output passed the limit. It holds the reader, so the pipe stays open until the caller
    /// drops it after the child is killed, and the child does not see a closed pipe and exit before
    /// its process group or job is ended.
    Limit(Box<dyn Send>),
    Io(io::Error),
}

type StreamResult = (Stream, Result<Vec<u8>, ReadFail>);

/// How many pipe readers may be alive in one process.
const MAX_LIVE_READERS: usize = 64;

/// The reserved or live pipe readers, including those left after cleanup.
static LIVE_READERS: ReaderSlots = ReaderSlots::new();

struct ReaderCounts {
    live: usize,
    retired: usize,
}

struct ReaderSlots {
    counts: Mutex<ReaderCounts>,
    changed: Condvar,
}

impl ReaderSlots {
    const fn new() -> Self {
        Self { counts: Mutex::new(ReaderCounts { live: 0, retired: 0 }), changed: Condvar::new() }
    }

    /// Reserve both readers, waiting for active runs until `deadline`. A run that finds both slots
    /// free at once is admitted whatever the deadline; a run that waited is admitted only before it.
    fn reserve(
        &'static self,
        max: usize,
        deadline: Option<(Duration, Instant)>,
        mut waiting: impl FnMut(),
        mut now: impl FnMut() -> Instant,
    ) -> Result<(ReaderRun, [ReaderSlot; 2]), RunError> {
        let mut counts = self.counts.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut waited = false;
        loop {
            if counts.retired.saturating_add(2) > max {
                return Err(RunError::Read(io::Error::other("too many pipe readers are still blocked on earlier runs")));
            }
            if counts.live + 2 <= max {
                if let Some((timeout, until)) = deadline.filter(|_| waited)
                    && now() >= until
                {
                    return Err(RunError::Timeout(timeout));
                }
                counts.live += 2;
                let run = Arc::new(Mutex::new(ReaderRunCount { live: 2, active: true }));
                let slots = std::array::from_fn(|_| ReaderSlot { pool: self, run: Some(Arc::clone(&run)) });
                return Ok((ReaderRun { pool: self, run }, slots));
            }
            waiting();
            waited = true;
            counts = match deadline {
                Some((timeout, until)) => {
                    let remaining = until.saturating_duration_since(now());
                    if remaining.is_zero() {
                        return Err(RunError::Timeout(timeout));
                    }
                    // Each wait is at most an hour, since Windows treats a wait of about 49.7 days
                    // or more as infinite; the loop checks `until` again after each one.
                    let step = remaining.min(Duration::from_secs(3600));
                    let (counts, _) = self.changed.wait_timeout(counts, step).unwrap_or_else(std::sync::PoisonError::into_inner);
                    if now() >= until {
                        return Err(RunError::Timeout(timeout));
                    }
                    counts
                }
                None => self.changed.wait(counts).unwrap_or_else(std::sync::PoisonError::into_inner),
            };
        }
    }
}

struct ReaderRunCount {
    live: usize,
    active: bool,
}

/// The readers of a run that has not finished cleanup.
struct ReaderRun {
    pool: &'static ReaderSlots,
    run: Arc<Mutex<ReaderRunCount>>,
}

impl Drop for ReaderRun {
    fn drop(&mut self) {
        let mut counts = self.pool.counts.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut run = self.run.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        run.active = false;
        counts.retired += run.live;
        self.pool.changed.notify_all();
    }
}

/// One reserved or live pipe reader, counted until it is dropped.
struct ReaderSlot {
    pool: &'static ReaderSlots,
    run: Option<Arc<Mutex<ReaderRunCount>>>,
}

impl ReaderSlot {
    /// Count a reader without an active run, or refuse it when `max` are already alive.
    #[cfg(test)]
    fn take(pool: &'static ReaderSlots, max: usize) -> Option<Self> {
        let mut counts = pool.counts.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if counts.live >= max {
            return None;
        }
        counts.live += 1;
        counts.retired += 1;
        Some(Self { pool, run: None })
    }
}

impl Drop for ReaderSlot {
    fn drop(&mut self) {
        let mut counts = self.pool.counts.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        counts.live -= 1;
        let retired = self.run.as_ref().is_none_or(|run| {
            let mut run = run.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            run.live -= 1;
            !run.active
        });
        if retired {
            counts.retired -= 1;
        }
        self.pool.changed.notify_all();
    }
}

/// A reader that could not start: the error, and the pipe when it was refused.
type ReaderRefused = (io::Error, Option<Box<dyn Send>>);

/// Runs `cmd` under `limits` and returns its exit status and output. The exit status is not
/// checked. The runner sets standard input, standard output and standard error, and on Unix the
/// process group; every other setting of `cmd` is kept, except that on Windows the Job Object
/// wrapper replaces any creation flags set with `CommandExt::creation_flags`. No caller in this
/// crate sets them. A timeout too long to set a deadline
/// returns [`RunError::InvalidTimeout`] without starting the program.
/// Before starting, it reserves two reader slots, waiting up to the timeout for active runs.
/// Readers left after cleanup that prevent a reservation cause [`RunError::Read`].
/// A slot wait that times out causes [`RunError::Timeout`]. Neither error starts the program.
#[cfg(test)]
pub(crate) fn run(cmd: Command, limits: RunLimits, seen: &mut Observed) -> Result<Output, RunError> {
    run_checked(cmd, limits, seen, || Ok(()))
}

/// Runs `cmd` as `run` does, with `check` called after the reader slots are reserved and right
/// before the program starts. An error from `check` is returned as [`RunError::Start`] and the
/// program does not start.
pub(crate) fn run_checked(cmd: Command, limits: RunLimits, seen: &mut Observed, check: impl FnOnce() -> io::Result<()>) -> Result<Output, RunError> {
    run_in(cmd, limits, seen, &LIVE_READERS, MAX_LIVE_READERS, || {}, check)
}

/// [`run_checked`] with the reader pool, its limit and a notification before each slot wait given.
fn run_in(
    mut cmd: Command,
    limits: RunLimits,
    seen: &mut Observed,
    readers: &'static ReaderSlots,
    max: usize,
    waiting: impl FnMut(),
    check: impl FnOnce() -> io::Result<()>,
) -> Result<Output, RunError> {
    let checked = match limits.timeout {
        Some(timeout) => Some((timeout, Instant::now().checked_add(timeout).ok_or(RunError::InvalidTimeout(timeout))?)),
        None => None,
    };
    let (_readers, [stdout_slot, stderr_slot]) = readers.reserve(max, checked, waiting, Instant::now)?;
    check().map_err(RunError::Start)?;
    cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut cmd, 0);
    let mut child = spawn(cmd).map_err(RunError::Start)?;
    seen.pid = Some(child.id());
    let deadline = checked.map(|(timeout, checked)| start_deadline(checked, Instant::now(), timeout));
    let (tx, rx) = mpsc::channel();
    let (stdout_pipe, stderr_pipe) = take_pipes(&mut child);
    if let Err((source, pipe)) = spawn_reader(stdout_slot, stdout_pipe, Stream::Stdout, limits.max_output_bytes, tx.clone()) {
        // A refused pipe closes only after `abort` has killed the child and its group or job.
        let failed = abort(&mut child, &rx, 0, seen, RunError::Read(source));
        drop(pipe);
        return failed;
    }
    if let Err((source, pipe)) = spawn_reader(stderr_slot, stderr_pipe, Stream::Stderr, limits.max_output_bytes, tx) {
        let failed = abort(&mut child, &rx, 1, seen, RunError::Read(source));
        drop(pipe);
        return failed;
    }
    let timeout = || RunError::Timeout(limits.timeout.unwrap_or_default());
    let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
    let mut pending = 2;
    while pending > 0 {
        let received = receive(&rx, deadline);
        if received.is_ok() {
            pending -= 1;
        }
        match received {
            Ok((Stream::Stdout, Ok(bytes))) => stdout = bytes,
            Ok((Stream::Stderr, Ok(bytes))) => stderr = bytes,
            Ok((stream, Err(ReadFail::Limit(pipe)))) => {
                // The pipe closes only after `abort` has killed the child and its group or job.
                let failed = abort(&mut child, &rx, pending, seen, RunError::OutputLimit { stream, limit: limits.max_output_bytes });
                drop(pipe);
                return failed;
            }
            Ok((_, Err(ReadFail::Io(source)))) => return abort(&mut child, &rx, pending, seen, RunError::Read(source)),
            Err(RecvTimeoutError::Timeout) => return abort(&mut child, &rx, pending, seen, timeout()),
            Err(RecvTimeoutError::Disconnected) => {
                let source = io::Error::other("a pipe reader stopped without a result");
                return abort(&mut child, &rx, 0, seen, RunError::Read(source));
            }
        }
    }
    // Both readers have finished, so a failed wait still leaves no pipe reader blocked.
    let status = wait_for_exit(&mut child, deadline).map_err(|e| {
        seen.pipes_closed = true;
        e.map_or_else(timeout, RunError::Read)
    })?;
    Ok(Output { status, stdout, stderr })
}

/// The deadline of a child started at `started`. The timeout counts from the start of the child, not
/// from the start of `spawn`'s retries. When `started + timeout` is too late for an `Instant`, the
/// deadline is `checked`, the one computed from the same timeout before the start.
fn start_deadline(checked: Instant, started: Instant, timeout: Duration) -> Instant {
    started.checked_add(timeout).unwrap_or(checked)
}

/// The next reader result, waiting until `deadline` or, without one, until a reader sends. Each
/// wait is at most an hour, since Windows treats a wait of about 49.7 days or more as infinite.
fn receive(rx: &Receiver<StreamResult>, deadline: Option<Instant>) -> Result<StreamResult, RecvTimeoutError> {
    let Some(deadline) = deadline else {
        return rx.recv().map_err(|_| RecvTimeoutError::Disconnected);
    };
    loop {
        let step = deadline.saturating_duration_since(Instant::now()).min(Duration::from_secs(3600));
        match rx.recv_timeout(step) {
            Err(RecvTimeoutError::Timeout) if Instant::now() < deadline => {}
            got => return got,
        }
    }
}

/// Read `r` to its end, or stop with [`ReadFail::Limit`] once it holds more than `cap` bytes.
fn read_capped(mut r: impl Read + Send + 'static, cap: usize) -> Result<Vec<u8>, ReadFail> {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        let n = match r.read(&mut chunk) {
            Ok(0) => return Ok(buf),
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(ReadFail::Io(e)),
        };
        if buf.len().saturating_add(n) > cap {
            return Err(ReadFail::Limit(Box::new(r)));
        }
        buf.extend_from_slice(&chunk[..n]);
    }
}

/// Read one pipe in its reserved slot and send the result with its stream.
fn spawn_reader(
    slot: ReaderSlot,
    pipe: Option<impl Read + Send + 'static>,
    stream: Stream,
    cap: usize,
    tx: Sender<StreamResult>,
) -> Result<(), ReaderRefused> {
    spawn_reader_in(Some(slot), pipe, stream, cap, tx, |body| {
        std::thread::Builder::new().name(format!("craft-testkit-process-{stream}")).spawn(body).map(drop)
    })
}

/// A thread body for one pipe reader.
type ReaderBody = Box<dyn FnOnce() + Send>;

/// [`spawn_reader`] with the slot and thread starter given. A missing slot refuses the reader.
/// When `start` fails, the pipe comes back with the error, still open, as for a refused reader.
fn spawn_reader_in<P: Read + Send + 'static>(
    slot: Option<ReaderSlot>,
    pipe: Option<P>,
    stream: Stream,
    cap: usize,
    tx: Sender<StreamResult>,
    start: impl FnOnce(ReaderBody) -> io::Result<()>,
) -> Result<(), ReaderRefused> {
    let Some(pipe) = pipe else {
        drop(slot);
        let _ = tx.send((stream, Ok(Vec::new())));
        return Ok(());
    };
    let Some(slot) = slot else {
        let e = io::Error::other("too many pipe readers are still blocked on earlier runs");
        return Err((e, Some(Box::new(pipe))));
    };
    // The caller keeps one handle on the pipe, so a body dropped by a failed `start` leaves it open.
    let held = std::sync::Arc::new(std::sync::Mutex::new(Some(pipe)));
    let reader = std::sync::Arc::clone(&held);
    let body: ReaderBody = Box::new(move || {
        let pipe = reader.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take();
        drop(reader);
        let result = match pipe {
            Some(pipe) => read_capped(pipe, cap),
            None => Err(ReadFail::Io(io::Error::other("the pipe was taken before its reader started"))),
        };
        // The slot is released once reading ends, before the result is sent, so a finished
        // reader is never counted as one left blocked after cleanup.
        drop(slot);
        let _ = tx.send((stream, result));
    });
    start(body).map_err(|e| (e, Some(Box::new(held) as Box<dyn Send>)))
}

/// Kill the child and reap it. On Unix the child leads its own process group, and the whole group
/// is signaled. A process the child started that still holds the output pipes ends too. On Windows
/// the child's job object is terminated, including descendants. The child must not have been
/// reaped yet: on Unix its process id, and with it the group id, can be reused after that.
fn kill_and_reap(child: &mut Child) {
    #[cfg(all(unix, not(target_os = "espidf")))]
    let _ = rustix::process::kill_process_group(rustix::process::Pid::from_child(child), rustix::process::Signal::KILL);
    let _ = child.kill();
    let _ = child.wait();
}

/// Kill and reap the child, then wait up to [`PIPE_GRACE`] for the `pending` pipe readers.
fn abort(child: &mut Child, rx: &Receiver<StreamResult>, mut pending: usize, seen: &mut Observed, e: RunError) -> Result<Output, RunError> {
    kill_and_reap(child);
    let until = Instant::now().checked_add(PIPE_GRACE).unwrap_or_else(Instant::now);
    while pending > 0 {
        match rx.recv_timeout(until.saturating_duration_since(Instant::now())) {
            Ok(_) => pending -= 1,
            Err(RecvTimeoutError::Disconnected) => pending = 0,
            Err(RecvTimeoutError::Timeout) => break,
        }
    }
    seen.pipes_closed = pending == 0;
    Err(e)
}

/// Start `cmd`, trying again up to 8 times while the program file is busy (`ETXTBSY`). A file is
/// busy for a moment after it was written while another thread starts a process, which happens
/// when a test writes a stand-in program and runs it.
#[cfg(not(windows))]
fn spawn(mut cmd: Command) -> io::Result<Child> {
    let mut pause = Duration::from_millis(1);
    for _ in 0..8 {
        match cmd.spawn() {
            Err(e) if e.kind() == io::ErrorKind::ExecutableFileBusy => std::thread::sleep(pause),
            started => return started,
        }
        pause *= 2;
    }
    cmd.spawn()
}

#[cfg(windows)]
fn spawn(cmd: Command) -> io::Result<Child> {
    use process_wrap::std::{CommandWrap, JobObject, KillOnDrop};
    let mut wrapped = CommandWrap::from(cmd);
    wrapped.wrap(KillOnDrop).wrap(JobObject);
    wrapped.spawn()
}

fn take_pipes(child: &mut Child) -> (Option<ChildStdout>, Option<ChildStderr>) {
    #[cfg(not(windows))]
    {
        (child.stdout.take(), child.stderr.take())
    }
    #[cfg(windows)]
    {
        (child.stdout().take(), child.stderr().take())
    }
}

/// How the child was seen to exit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Exited {
    /// The child has exited and is not reaped, so its process group or job can still be ended.
    Unreaped,
    /// The look reaped the child. Its process id, and with it the group id, can be reused.
    #[cfg(not(windows))]
    Reaped,
}

/// Whether the child has exited, without reaping it where `waitid` works. When `waitid` fails, as
/// in a sandbox that refuses it, this falls back to `try_wait`, which reaps the child.
#[cfg(all(
    unix,
    not(any(
        target_os = "openbsd",
        target_os = "redox",
        target_os = "cygwin",
        target_os = "fuchsia",
        target_os = "espidf",
        target_os = "horizon",
        target_os = "vita"
    ))
))]
fn child_exited(child: &mut Child) -> io::Result<Option<Exited>> {
    use rustix::process::{Pid, WaitId, WaitIdOptions, waitid};
    let options = WaitIdOptions::EXITED | WaitIdOptions::NOWAIT | WaitIdOptions::NOHANG;
    match waitid(WaitId::Pid(Pid::from_child(child)), options) {
        Ok(seen) => Ok(seen.map(|_| Exited::Unreaped)),
        Err(_) => Ok(child.try_wait()?.map(|_| Exited::Reaped)),
    }
}

/// Whether the child has exited. Without `waitid` this reaps it.
#[cfg(not(any(
    windows,
    all(
        unix,
        not(any(
            target_os = "openbsd",
            target_os = "redox",
            target_os = "cygwin",
            target_os = "fuchsia",
            target_os = "espidf",
            target_os = "horizon",
            target_os = "vita"
        ))
    )
)))]
fn child_exited(child: &mut Child) -> io::Result<Option<Exited>> {
    Ok(child.try_wait()?.map(|_| Exited::Reaped))
}

/// Whether the child has exited. `JobObjectChild::try_wait` in process-wrap 11 reports an exit only
/// once every process in the job has ended, so this asks the wrapper below it, which passes the
/// call to the child's own `try_wait`. `spawn` applies `KillOnDrop` first and `JobObject` over it,
/// so the outer wrapper is the job. The process handle stays open, so the job can still be ended.
#[cfg(windows)]
fn child_exited(child: &mut Child) -> io::Result<Option<Exited>> {
    Ok(child.inner_mut().try_wait()?.map(|_| Exited::Unreaped))
}

/// The exit status of a child that has exited, reaping it.
#[cfg(not(windows))]
fn reap(child: &mut Child) -> io::Result<ExitStatus> {
    child.wait()
}

/// The exit status of a child that has exited, from the wrapper below the job, as in
/// [`child_exited`].
#[cfg(windows)]
fn reap(child: &mut Child) -> io::Result<ExitStatus> {
    child.inner_mut().wait()
}

/// Wait for a child whose pipes have closed. Past `deadline` it is killed and reaped, and the
/// error is `None`; a failed wait kills and reaps it too and returns the error.
fn wait_for_exit(child: &mut Child, deadline: Option<Instant>) -> Result<ExitStatus, Option<io::Error>> {
    wait_for_exit_with(child, deadline, Instant::now, child_exited, std::thread::sleep)
}

/// [`wait_for_exit`] with the clock, the look at the child and the pause between looks given. The deadline is checked before
/// each look, and an exit first seen after the deadline is a timeout. The look does not reap the
/// child where `waitid` works, so on a timeout its process group or job is killed before the child
/// is reaped, and a descendant still in it ends too.
fn wait_for_exit_with(
    child: &mut Child,
    deadline: Option<Instant>,
    mut now: impl FnMut() -> Instant,
    mut child_exited: impl FnMut(&mut Child) -> io::Result<Option<Exited>>,
    mut sleep: impl FnMut(Duration),
) -> Result<ExitStatus, Option<io::Error>> {
    let mut pause = Duration::from_millis(1);
    loop {
        if deadline.is_some_and(|deadline| deadline.checked_duration_since(now()).is_none()) {
            kill_and_reap(child);
            return Err(None);
        }
        match child_exited(child) {
            Ok(Some(exited)) if deadline.is_some_and(|deadline| now() > deadline) => {
                if exited == Exited::Unreaped {
                    kill_and_reap(child);
                }
                return Err(None);
            }
            Ok(Some(_)) => {
                return reap(child).map_err(|e| {
                    kill_and_reap(child);
                    Some(e)
                });
            }
            Ok(None) => {}
            Err(e) => {
                kill_and_reap(child);
                return Err(Some(e));
            }
        }
        // The time left is read again after the look, so a deadline that passed during it ends the
        // wait without a sleep.
        match deadline.map(|deadline| deadline.checked_duration_since(now())) {
            Some(None) => continue,
            Some(Some(left)) => sleep(left.min(pause)),
            None => sleep(pause),
        }
        pause = (pause * 2).min(Duration::from_millis(50));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    const LIMITS: RunLimits = RunLimits { max_output_bytes: 1024, timeout: Some(Duration::from_secs(60)) };

    /// `/bin/sh -c script`.
    #[cfg(unix)]
    fn sh(script: &str) -> Command {
        let mut command = Command::new("/bin/sh");
        command.args(["-c", script]);
        command
    }

    /// Whether a process with this id still exists, reaped or not. An unreaped child stays visible.
    #[cfg(unix)]
    fn process_exists(pid: u32) -> bool {
        Command::new("sh").arg("-c").arg(format!("kill -0 {pid} 2>/dev/null")).status().unwrap().success()
    }

    /// A child of `sh -c 'exit 0'`. The clock tests pass [`seen_exited`] as the look at it, so they
    /// do not depend on `waitid`, which a sandbox may refuse.
    #[cfg(unix)]
    fn exiting_child() -> Child {
        spawn(sh("exit 0")).unwrap()
    }

    /// A look at the child that reports it exited and not reaped. `reap` waits for the real exit.
    #[cfg(unix)]
    fn seen_exited(_: &mut Child) -> io::Result<Option<Exited>> {
        Ok(Some(Exited::Unreaped))
    }

    /// A child that leads its own process group exits after starting a descendant in the group, and
    /// its exit is first seen after the deadline. The group is killed, so the descendant ends. The
    /// descendant is the only process left holding standard error. Once the test closes standard
    /// input, a descendant that survived writes to standard error and exits, and one that was
    /// killed has closed the stream without writing.
    #[cfg(all(
        unix,
        not(any(
            target_os = "openbsd",
            target_os = "redox",
            target_os = "cygwin",
            target_os = "fuchsia",
            target_os = "espidf",
            target_os = "horizon",
            target_os = "vita"
        ))
    ))]
    #[test]
    fn an_exit_seen_after_the_deadline_ends_the_childs_group() {
        // The descendant waits for the test to close standard input, then writes to standard error.
        let mut cmd = sh("exec 3<&0; { read -r line <&3; echo survived >&2; } </dev/null >/dev/null & echo $!");
        cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        std::os::unix::process::CommandExt::process_group(&mut cmd, 0);
        let mut child = spawn(cmd).unwrap();
        let mut line = String::new();
        child.stdout.take().unwrap().read_to_string(&mut line).unwrap();
        let descendant: u32 = line.trim().parse().unwrap();
        // A surviving descendant exits once `stdin` is dropped, on a failed assertion too.
        let (stdin, mut stderr) = (child.stdin.take().unwrap(), child.stderr.take().unwrap());
        // Standard output reached its end, so the shell has closed it on exit. The look reports
        // the exit unreaped without `waitid`, which a sandbox may refuse.
        let deadline = Instant::now();
        let mut reads = [deadline, deadline + Duration::from_secs(1)].into_iter();
        let result = wait_for_exit_with(
            &mut child,
            Some(deadline),
            || reads.next().unwrap_or(deadline + Duration::from_secs(1)),
            seen_exited,
            std::thread::sleep,
        );
        assert!(matches!(result, Err(None)), "{result:?}");
        drop(stdin);
        let mut rest = Vec::new();
        stderr.read_to_end(&mut rest).unwrap();
        assert!(rest.is_empty(), "descendant {descendant} survived the timeout: {:?}", String::from_utf8_lossy(&rest));
    }

    #[test]
    fn a_deadline_too_late_after_the_start_is_the_checked_one() {
        let checked = Instant::now();
        // The largest whole-second timeout that still fits after `checked`.
        let (mut low, mut high) = (0u64, u64::MAX);
        while low < high {
            let mid = low + (high - low).div_ceil(2);
            if checked.checked_add(Duration::from_secs(mid)).is_some() { low = mid } else { high = mid - 1 }
        }
        let timeout = Duration::from_secs(low);
        let started = checked + Duration::from_secs(2);
        assert!(started.checked_add(timeout).is_none());
        assert_eq!(start_deadline(checked + timeout, started, timeout), checked + timeout);
        assert_eq!(start_deadline(checked, started, Duration::from_secs(5)), started + Duration::from_secs(5));
    }

    /// A reader thread that cannot start returns its pipe with the error, still open.
    #[test]
    fn a_reader_thread_that_cannot_start_returns_its_pipe_still_open() {
        static LIVE: ReaderSlots = ReaderSlots::new();
        let closed = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (tx, _rx) = mpsc::channel();
        let got = spawn_reader_in(ReaderSlot::take(&LIVE, 1), Some(Closes(&[], closed.clone())), Stream::Stdout, 10, tx, |body| {
            drop(body);
            Err(io::Error::other("no thread"))
        });
        let Err((_, pipe)) = got else { panic!("a failed thread start must be an error") };
        assert!(!closed.load(Ordering::SeqCst), "the pipe closed when the thread could not start");
        assert!(pipe.is_some(), "the pipe must come back with the error");
        drop(pipe);
        assert!(closed.load(Ordering::SeqCst));
        assert_eq!(LIVE.counts.lock().unwrap().live, 0, "the reader slot must be given back");
    }

    #[cfg(unix)]
    #[test]
    fn an_exit_observed_after_the_deadline_is_a_timeout() {
        let deadline = Instant::now();
        let observed = deadline + Duration::from_secs(1);
        let result = wait_for_exit_with(&mut exiting_child(), Some(deadline), || observed, seen_exited, std::thread::sleep);
        assert!(matches!(result, Err(None)), "{result:?}");
        assert!(wait_for_exit_with(&mut exiting_child(), Some(deadline), || deadline, seen_exited, std::thread::sleep).is_ok());
    }

    /// The clock passes the deadline between the check before the look at the child and the exit
    /// it sees, so the exit is a timeout.
    #[cfg(unix)]
    #[test]
    fn an_exit_seen_after_the_clock_passes_the_deadline_is_a_timeout() {
        let deadline = Instant::now();
        let mut reads = [deadline, deadline + Duration::from_secs(1)].into_iter();
        let result = wait_for_exit_with(
            &mut exiting_child(),
            Some(deadline),
            || reads.next().unwrap_or(deadline + Duration::from_secs(1)),
            seen_exited,
            std::thread::sleep,
        );
        assert!(matches!(result, Err(None)), "{result:?}");
    }

    /// The deadline passes during a look that finds the child still running, so the wait ends
    /// without sleeping first.
    #[cfg(unix)]
    #[test]
    fn a_deadline_that_passes_during_a_look_is_not_slept_past() {
        let deadline = Instant::now() + Duration::from_secs(3600);
        let mut reads = [deadline - Duration::from_secs(3600)].into_iter();
        let mut slept = Vec::new();
        let mut child = spawn(sh("exec sleep 1000")).unwrap();
        let result = wait_for_exit_with(
            &mut child,
            Some(deadline),
            || reads.next().unwrap_or(deadline + Duration::from_secs(1)),
            |_| Ok(None),
            |pause| slept.push(pause),
        );
        assert!(matches!(result, Err(None)), "{result:?}");
        assert!(slept.is_empty(), "the wait slept {slept:?} after its deadline");
    }

    #[test]
    fn output_is_read_up_to_the_limit() {
        assert_eq!(read_capped(&[7u8; 100][..], 100).ok(), Some(vec![7u8; 100]));
        assert!(matches!(read_capped(&[7u8; 101][..], 100), Err(ReadFail::Limit(_))));
        assert_eq!(read_capped(&[][..], 0).ok(), Some(Vec::new()));
    }

    /// A reader that sets its flag when it is dropped, standing in for a pipe that closes.
    struct Closes(&'static [u8], std::sync::Arc<std::sync::atomic::AtomicBool>);

    impl Read for Closes {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            self.0.read(buf)
        }
    }

    impl Drop for Closes {
        fn drop(&mut self) {
            self.1.store(true, Ordering::SeqCst);
        }
    }

    /// The pipe stays open past the output limit until the caller drops the failure, so the child
    /// is still running when the run kills it and its group or job.
    #[test]
    fn output_over_the_limit_keeps_the_pipe_open() {
        let closed = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let failed = read_capped(Closes(&[7u8; 101], closed.clone()), 100);
        assert!(matches!(failed, Err(ReadFail::Limit(_))));
        assert!(!closed.load(Ordering::SeqCst), "the pipe closed when the limit was passed");
        drop(failed);
        assert!(closed.load(Ordering::SeqCst));
    }

    #[test]
    fn reader_slots_stop_at_the_limit_and_come_back_when_dropped() {
        static LIVE: ReaderSlots = ReaderSlots::new();
        let first = ReaderSlot::take(&LIVE, 2).expect("first slot");
        let _second = ReaderSlot::take(&LIVE, 2).expect("second slot");
        assert!(ReaderSlot::take(&LIVE, 2).is_none(), "a third slot must be refused");
        assert_eq!(LIVE.counts.lock().unwrap().live, 2);
        drop(first);
        assert_eq!(LIVE.counts.lock().unwrap().live, 1);
        assert!(ReaderSlot::take(&LIVE, 2).is_some(), "a dropped slot must be reusable");
    }

    #[test]
    fn a_run_waits_for_a_live_reader_slot_and_then_starts() {
        static LIVE: ReaderSlots = ReaderSlots::new();
        let (_run, [slot, _other]) = LIVE.reserve(3, None, || {}, Instant::now).unwrap();
        let (tx, rx) = mpsc::channel();
        let mut body = None;
        let started = spawn_reader_in(Some(slot), Some(&[][..]), Stream::Stdout, 10, tx, |reader| {
            body = Some(reader);
            Ok(())
        });
        assert!(started.is_ok());
        let (events, observed) = mpsc::channel();
        let worker = std::thread::spawn(move || {
            let mut cmd = Command::new(std::env::current_exe().unwrap());
            cmd.arg("--help");
            let mut seen = Observed::default();
            let limits = RunLimits { max_output_bytes: usize::MAX, timeout: None };
            let result = run_in(
                cmd,
                limits,
                &mut seen,
                &LIVE,
                3,
                || {
                    events.send(None).unwrap();
                },
                || Ok(()),
            );
            events.send(Some((result, seen))).unwrap();
        });
        assert!(observed.recv().unwrap().is_none(), "the run must wait before starting its program");
        assert!(matches!(observed.try_recv(), Err(mpsc::TryRecvError::Empty) | Ok(None)));
        body.unwrap()();
        assert!(rx.recv().unwrap().1.is_ok());
        let (result, seen) = loop {
            if let Some(finished) = observed.recv().unwrap() {
                break finished;
            }
        };
        assert!(result.unwrap().status.success());
        assert!(seen.pid.is_some());
        worker.join().unwrap();
        assert!(ReaderSlot::take(&LIVE, 3).is_some(), "completed readers must release their slots");
    }

    /// The start check runs after the slot wait. A change made while the run waits, standing in for
    /// a file that appears beside the program, makes the check fail, and the program does not start.
    #[test]
    fn the_start_check_runs_after_the_slot_wait() {
        use std::sync::Arc;
        use std::sync::atomic::AtomicBool;
        static LIVE: ReaderSlots = ReaderSlots::new();
        let (run, slots) = LIVE.reserve(2, None, || {}, Instant::now).unwrap();
        let changed = Arc::new(AtomicBool::new(false));
        let (events, observed) = mpsc::channel();
        let worker = {
            let changed = Arc::clone(&changed);
            std::thread::spawn(move || {
                let mut cmd = Command::new(std::env::current_exe().unwrap());
                cmd.arg("--help");
                let mut seen = Observed::default();
                let limits = RunLimits { max_output_bytes: usize::MAX, timeout: None };
                let check = || if changed.load(Ordering::SeqCst) { Err(io::Error::from(io::ErrorKind::InvalidInput)) } else { Ok(()) };
                let result = run_in(cmd, limits, &mut seen, &LIVE, 2, || events.send(None).unwrap(), check);
                events.send(Some((result, seen))).unwrap();
            })
        };
        assert!(observed.recv().unwrap().is_none(), "the run must wait for its slots");
        changed.store(true, Ordering::SeqCst);
        // The slots go before their run, so the waiter never sees them retired.
        drop(slots);
        drop(run);
        let (result, seen) = loop {
            if let Some(finished) = observed.recv().unwrap() {
                break finished;
            }
        };
        worker.join().unwrap();
        assert!(matches!(result, Err(RunError::Start(ref e)) if e.kind() == io::ErrorKind::InvalidInput), "{result:?}");
        assert!(seen.pid.is_none(), "a failed start check must not start the program");
    }

    #[test]
    fn a_waiting_run_is_refused_when_live_readers_remain_after_cleanup() {
        static LIVE: ReaderSlots = ReaderSlots::new();
        let (run, slots) = LIVE.reserve(2, None, || {}, Instant::now).unwrap();
        let (events, observed) = mpsc::channel();
        let worker = std::thread::spawn(move || {
            let mut seen = Observed::default();
            let result = run_in(
                Command::new(""),
                RunLimits { max_output_bytes: 10, timeout: None },
                &mut seen,
                &LIVE,
                2,
                || {
                    events.send(None).unwrap();
                },
                || Ok(()),
            );
            events.send(Some((result, seen))).unwrap();
        });
        assert!(observed.recv().unwrap().is_none(), "active readers must make the run wait");
        drop(run);
        let (result, seen) = loop {
            if let Some(finished) = observed.recv().unwrap() {
                break finished;
            }
        };
        assert!(matches!(result, Err(RunError::Read(_))), "{result:?}");
        assert!(seen.pid.is_none(), "a refused run must not start a child");
        worker.join().unwrap();
        drop(slots);
        assert!(LIVE.reserve(2, None, || {}, Instant::now).is_ok(), "readers that finish after cleanup must release their slots");
    }

    #[test]
    fn waiting_for_live_reader_slots_respects_the_timeout() {
        static LIVE: ReaderSlots = ReaderSlots::new();
        let (_run, _slots) = LIVE.reserve(2, None, || {}, Instant::now).unwrap();
        let mut seen = Observed::default();
        // No slot is released, so the wait ends at the timeout whatever its length.
        let timeout = Duration::from_millis(1);
        let limits = RunLimits { max_output_bytes: 10, timeout: Some(timeout) };
        let mut waits = 0;
        let result = run_in(Command::new(""), limits, &mut seen, &LIVE, 2, || waits += 1, || Ok(()));
        assert!(matches!(result, Err(RunError::Timeout(t)) if t == timeout), "{result:?}");
        assert!(waits > 0, "the run must have waited for a slot");
        assert!(seen.pid.is_none(), "a slot timeout must not start a child");
    }

    /// Slots free up while a run waits, and the clock passes the deadline after the check that
    /// follows the wait. The run is not admitted. A run that finds both slots free is admitted with
    /// a deadline already reached.
    #[test]
    fn a_run_that_waited_is_not_admitted_past_its_deadline() {
        use std::cell::Cell;
        static LIVE: ReaderSlots = ReaderSlots::new();
        let until = Instant::now() + Duration::from_secs(7200);
        let timeout = Duration::from_secs(1);
        let (run, slots) = LIVE.reserve(2, None, || {}, Instant::now).unwrap();
        let (wait_started, release) = mpsc::channel::<()>();
        // The slots go before their run, so the waiter never sees them retired.
        let releaser = std::thread::spawn(move || {
            release.recv().unwrap();
            drop(slots);
            drop(run);
        });
        // The reads since the last notification: the one that sizes the wait and the check after it
        // are before the deadline, and the one at admission, and any later one, is past it.
        let reads = Cell::new(0);
        let clock = || {
            reads.set(reads.get() + 1);
            match reads.get() {
                1 => until - Duration::from_secs(3600),
                2 => until - Duration::from_nanos(1),
                _ => until + Duration::from_secs(1),
            }
        };
        let notify = || {
            reads.set(0);
            let _ = wait_started.send(());
        };
        let got = LIVE.reserve(2, Some((timeout, until)), notify, clock);
        assert!(matches!(got, Err(RunError::Timeout(t)) if t == timeout), "{:?}", got.map(drop));
        releaser.join().unwrap();
        let now = Instant::now();
        assert!(LIVE.reserve(2, Some((Duration::ZERO, now)), || {}, || now).is_ok(), "free slots must admit a zero timeout");
    }

    #[test]
    fn leaked_readers_refuse_a_run_before_it_starts() {
        static LIVE: ReaderSlots = ReaderSlots::new();
        let _slot = ReaderSlot::take(&LIVE, 2).unwrap();
        let mut seen = Observed::default();
        let result = run_in(Command::new(""), LIMITS, &mut seen, &LIVE, 2, || {}, || Ok(()));
        assert!(matches!(result, Err(RunError::Read(_))), "{result:?}");
        assert!(seen.pid.is_none(), "a refused run must not start a child");
        assert_eq!(LIVE.counts.lock().unwrap().live, 1, "a refused pair must not reserve one slot");
    }

    #[test]
    fn a_refused_reader_returns_its_pipe_still_open() {
        use std::sync::Arc;
        struct Pipe(Arc<AtomicUsize>);
        impl Read for Pipe {
            fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
                Ok(0)
            }
        }
        impl Drop for Pipe {
            fn drop(&mut self) {
                self.0.fetch_add(1, Ordering::AcqRel);
            }
        }
        static FULL: ReaderSlots = ReaderSlots::new();
        let _slot = ReaderSlot::take(&FULL, 1).unwrap();
        let closed = Arc::new(AtomicUsize::new(0));
        let (tx, _rx) = mpsc::channel();
        let Err((_, pipe)) = spawn_reader_in(ReaderSlot::take(&FULL, 1), Some(Pipe(closed.clone())), Stream::Stdout, 10, tx, |_| Ok(())) else {
            panic!("a full reader count must refuse the pipe");
        };
        assert_eq!(closed.load(Ordering::Acquire), 0, "the refused pipe must stay open");
        assert!(pipe.is_some(), "the refused pipe must come back with the error");
        drop(pipe);
        assert_eq!(closed.load(Ordering::Acquire), 1);
    }

    #[cfg(unix)]
    #[test]
    fn version_child_is_reaped_after_timeout() {
        let mut seen = Observed::default();
        // The child writes nothing and a zero timeout has passed when the wait starts, so the result
        // does not depend on timing.
        let limits = RunLimits { max_output_bytes: 1024, timeout: Some(Duration::ZERO) };
        let got = run(sh("exec sleep 1000"), limits, &mut seen);
        assert!(matches!(got, Err(RunError::Timeout(_))), "the child must time out: {got:?}");
        let pid = seen.pid.unwrap();
        assert!(!process_exists(pid), "child {pid} was left running or unreaped");
    }

    #[test]
    fn timeout_without_a_deadline_is_an_error() {
        let mut seen = Observed::default();
        let limits = RunLimits { max_output_bytes: 1024, timeout: Some(Duration::MAX) };
        let got = run(Command::new("craft-testkit-no-such-program"), limits, &mut seen);
        assert!(matches!(got, Err(RunError::InvalidTimeout(Duration::MAX))), "{got:?}");
        assert_eq!(seen.pid, None, "the program must not start");
    }

    #[cfg(unix)]
    #[test]
    fn version_child_is_reaped_after_output_limit() {
        let mut seen = Observed::default();
        let got = run(sh("exec yes"), LIMITS, &mut seen);
        assert!(matches!(got, Err(RunError::OutputLimit { stream: Stream::Stdout, limit: 1024 })), "{got:?}");
        let pid = seen.pid.unwrap();
        assert!(!process_exists(pid), "child {pid} was left running or unreaped");
    }

    /// A child that closes both pipes and then runs past the timeout fails in the exit wait, after
    /// both readers have finished, so the run reports its pipes closed.
    #[cfg(unix)]
    #[test]
    fn a_timeout_after_the_pipes_close_reports_them_closed() {
        let mut seen = Observed::default();
        let limits = RunLimits { max_output_bytes: 1024, timeout: Some(Duration::from_millis(200)) };
        let got = run(sh("exec >&- 2>&-; exec sleep 1000"), limits, &mut seen);
        assert!(matches!(got, Err(RunError::Timeout(_))), "{got:?}");
        assert!(seen.pipes_closed, "a run that failed after both readers finished reported its pipes open");
    }

    #[cfg(unix)]
    #[test]
    fn the_output_limit_names_the_stream() {
        let got = run(sh("exec yes >&2"), LIMITS, &mut Observed::default());
        assert!(matches!(got, Err(RunError::OutputLimit { stream: Stream::Stderr, limit: 1024 })), "{got:?}");
    }

    #[cfg(unix)]
    #[test]
    fn a_run_without_a_timeout_returns_the_exit_status() {
        let limits = RunLimits { max_output_bytes: 1024, timeout: None };
        let out = run(sh("printf x; printf y >&2; exit 3"), limits, &mut Observed::default()).unwrap();
        assert_eq!(out.status.code(), Some(3));
        assert_eq!((out.stdout.as_slice(), out.stderr.as_slice()), (&b"x"[..], &b"y"[..]));
    }

    /// A descendant that holds neither output pipe does not hold up a successful run: the run ends
    /// when the child has exited and both pipes have closed.
    #[cfg(unix)]
    #[test]
    fn a_descendant_without_the_pipes_does_not_hold_up_a_successful_run() {
        let mut seen = Observed::default();
        let limits = RunLimits { max_output_bytes: 1024, timeout: None };
        let got = run(sh("sleep 1000 </dev/null >/dev/null 2>&1 & echo started"), limits, &mut seen);
        let pid = seen.pid.unwrap();
        // A successful run leaves the rest of the child's group running; end it here.
        let _ = Command::new("/bin/sh").args(["-c", &format!("kill -s KILL -- -{pid}")]).status();
        let out = got.unwrap();
        assert!(out.status.success());
        assert_eq!(out.stdout, b"started\n");
    }

    /// On Windows, a successful run waits for the child alone. A descendant that holds neither
    /// output pipe stays in the job until `run` returns and closes it.
    #[cfg(windows)]
    #[test]
    fn a_descendant_without_the_pipes_does_not_hold_up_a_successful_run() {
        let powershell = std::path::PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join("System32/WindowsPowerShell/v1.0/powershell.exe");
        // `Start-Process -WindowStyle Hidden` starts the descendant through the shell, which does
        // not pass it the child's handles, so it holds neither output pipe.
        let script = "$null = Start-Process -FilePath $env:CRAFT_TEST_PROCESS_POWERSHELL -ArgumentList '-NoLogo','-NoProfile','-NonInteractive','-Command','Start-Sleep -Seconds 1000' -WindowStyle Hidden -PassThru; 'started'";
        let mut command = Command::new(&powershell);
        command.args(["-NoLogo", "-NoProfile", "-NonInteractive", "-Command", script]);
        command.env("CRAFT_TEST_PROCESS_POWERSHELL", &powershell);
        let got = run(command, LIMITS, &mut Observed::default());
        let out = got.unwrap();
        assert!(out.status.success(), "{out:?}");
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "started");
    }

    /// On Windows, a descendant still running when a successful run returns ends when `run` closes
    /// the job.
    #[cfg(windows)]
    #[test]
    fn a_successful_run_ends_the_descendants_left_in_the_job() {
        use std::io::Write;
        use std::net::TcpListener;
        use std::path::PathBuf;

        let directory = Scratch::new("windows-job-close");
        let ready = directory.0.join("ready");
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut started = [0];
            stream.read_exact(&mut started).unwrap();
            tx.send(stream.try_clone().unwrap()).unwrap();
            stream.write_all(&[1]).unwrap();
        });
        let powershell = PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join("System32/WindowsPowerShell/v1.0/powershell.exe");
        let script = r#"
$ErrorActionPreference = 'Stop'
$descendant = @'
$ErrorActionPreference = 'Stop'
$client = [Net.Sockets.TcpClient]::new('127.0.0.1', [int]$env:CRAFT_TEST_PROCESS_PORT)
$stream = $client.GetStream()
$stream.WriteByte(1)
$null = $stream.ReadByte()
[IO.File]::WriteAllText($env:CRAFT_TEST_PROCESS_READY, 'ready')
$null = $stream.ReadByte()
$stream.WriteByte(1)
$client.Dispose()
'@
$encoded = [Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($descendant))
$started = Start-Process -FilePath $env:CRAFT_TEST_PROCESS_POWERSHELL -ArgumentList '-NoLogo','-NoProfile','-NonInteractive','-EncodedCommand',$encoded -WindowStyle Hidden -PassThru
while (-not [IO.File]::Exists($env:CRAFT_TEST_PROCESS_READY)) {
    if ($started.HasExited) { exit 2 }
    [Threading.Thread]::Yield() | Out-Null
}
"#;
        let mut command = Command::new(&powershell);
        command.args(["-NoLogo", "-NoProfile", "-NonInteractive", "-Command", script]);
        command.env("CRAFT_TEST_PROCESS_PORT", port.to_string());
        command.env("CRAFT_TEST_PROCESS_READY", &ready);
        command.env("CRAFT_TEST_PROCESS_POWERSHELL", &powershell);
        let got = run(command, LIMITS, &mut Observed::default());
        let out = got.unwrap();
        assert!(out.status.success(), "{out:?}");
        let mut held = rx.try_recv().expect("the descendant connected before the child exited");
        let _ = held.write_all(&[1]);
        let mut byte = [0];
        let read = held.read(&mut byte).or_else(|e| match e.kind() {
            io::ErrorKind::ConnectionReset | io::ErrorKind::ConnectionAborted => Ok(0),
            _ => Err(e),
        });
        assert_eq!(read.unwrap(), 0, "the descendant survived the successful run");
    }

    #[cfg(windows)]
    #[test]
    fn windows_descendants_release_the_output_pipes_after_abort() {
        use std::io::Write;
        use std::net::TcpListener;
        use std::path::PathBuf;

        let directory = Scratch::new("windows-descendant");
        let ready = directory.0.join("ready");
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut started = [0];
            stream.read_exact(&mut started).unwrap();
            tx.send(stream.try_clone().unwrap()).unwrap();
            stream.write_all(&[1]).unwrap();
        });
        let powershell = PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join("System32/WindowsPowerShell/v1.0/powershell.exe");
        let script = r#"
$ErrorActionPreference = 'Stop'
$child = @'
$ErrorActionPreference = 'Stop'
$client = [Net.Sockets.TcpClient]::new('127.0.0.1', [int]$env:CRAFT_TEST_ORACLE_PORT)
$stream = $client.GetStream()
$stream.WriteByte(1)
$null = $stream.ReadByte()
[IO.File]::WriteAllText($env:CRAFT_TEST_ORACLE_READY, 'ready')
$null = $stream.ReadByte()
'@
$encoded = [Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($child))
$info = [Diagnostics.ProcessStartInfo]::new()
$info.FileName = $env:CRAFT_TEST_ORACLE_POWERSHELL
$info.Arguments = '-NoLogo -NoProfile -NonInteractive -EncodedCommand ' + $encoded
$info.UseShellExecute = $false
$started = [Diagnostics.Process]::Start($info)
while (-not [IO.File]::Exists($env:CRAFT_TEST_ORACLE_READY)) {
    if ($started.HasExited) { exit 2 }
    [Threading.Thread]::Yield() | Out-Null
}
$output = [Console]::OpenStandardOutput()
$bytes = [byte[]]::new(8192)
$output.Write($bytes, 0, $bytes.Length)
$output.Flush()
"#;
        let mut command = Command::new(&powershell);
        command.args(["-NoLogo", "-NoProfile", "-NonInteractive", "-Command", script]);
        command.env("CRAFT_TEST_ORACLE_PORT", port.to_string());
        command.env("CRAFT_TEST_ORACLE_READY", &ready);
        command.env("CRAFT_TEST_ORACLE_POWERSHELL", &powershell);
        let mut seen = Observed::default();
        // The timeout only bounds a broken run; the output limit ends a working one.
        let limits = RunLimits { max_output_bytes: 1024, timeout: Some(Duration::from_secs(60)) };
        let got = run(command, limits, &mut seen);
        let mut held = rx.try_recv().expect("the descendant connected before the output limit");
        let _ = held.write_all(&[1]);
        drop(held);
        assert!(matches!(got, Err(RunError::OutputLimit { .. })), "{got:?}");
        assert!(seen.pipes_closed, "a descendant kept the output pipe readers blocked after abort");
    }

    /// A process the child started in the background keeps standard error open. Killing the child's
    /// process group ends it, so both pipe readers finish.
    #[cfg(unix)]
    #[test]
    fn descendants_holding_the_pipes_are_killed_with_the_child() {
        let mut seen = Observed::default();
        let got = run(sh("sleep 1000 &\nexec yes"), LIMITS, &mut seen);
        assert!(matches!(got, Err(RunError::OutputLimit { .. })), "{got:?}");
        assert!(seen.pipes_closed, "a pipe reader was left blocked on a pipe a descendant holds");
    }

    /// A new folder under the system temporary folder, removed with its contents on drop.
    struct Scratch(std::path::PathBuf);

    impl Scratch {
        fn new(tag: &str) -> Self {
            static N: AtomicUsize = AtomicUsize::new(0);
            let n = N.fetch_add(1, Ordering::Relaxed);
            let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
            let dir = std::env::temp_dir().join(format!("craft-testkit-process-{tag}-{}-{nanos:x}-{n}", std::process::id()));
            std::fs::create_dir(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// The role `tree_member` plays: unset for a normal test run, `parent` or `grandchild` otherwise.
    const TREE_ROLE: &str = "CRAFT_TESTKIT_PROCESS_TREE_ROLE";
    /// The file the parent writes the grandchild's process id to.
    const TREE_MARKER: &str = "CRAFT_TESTKIT_PROCESS_TREE_MARKER";
    /// The file the test holds locked while the grandchild may run.
    const TREE_LOCK: &str = "CRAFT_TESTKIT_PROCESS_TREE_LOCK";
    /// The loopback port the grandchild connects to once its test body runs.
    const TREE_READY: &str = "CRAFT_TESTKIT_PROCESS_TREE_READY";

    /// This test binary run on `process::tests::tree_member` alone, with its output inherited.
    fn tree_member_command(role: &str, marker: &std::path::Path, lock: &std::path::Path) -> Command {
        let mut cmd = Command::new(std::env::current_exe().unwrap());
        cmd.args(["--exact", "process::tests::tree_member", "--nocapture", "--test-threads=1"])
            .env(TREE_ROLE, role)
            .env(TREE_MARKER, marker)
            .env(TREE_LOCK, lock);
        cmd
    }

    /// Passes at once in a normal run. As `parent` it starts a `grandchild`, which inherits the
    /// parent's standard output and error, waits until the grandchild connects to its loopback
    /// listener, writes the grandchild's process id to the marker and then writes to standard output
    /// until a write fails. As `grandchild` it connects, so the test harness has written its own
    /// lines by then, and waits to take the lock on the lock file, which the test holds until it
    /// ends. It holds a second connection until it ends and writes a byte if it takes the lock.
    /// Dropping the test's connection ends the grandchild's acknowledgment read. Dropping the
    /// test's lock file releases the lock, so a surviving grandchild writes its byte and returns.
    #[test]
    fn tree_member() {
        let (Some(role), Some(marker), Some(lock)) = (std::env::var_os(TREE_ROLE), std::env::var_os(TREE_MARKER), std::env::var_os(TREE_LOCK)) else {
            return;
        };
        let (marker, lock) = (std::path::PathBuf::from(marker), std::path::PathBuf::from(lock));
        if role == "grandchild" {
            let exit_port: u16 = std::fs::read_to_string(marker.with_extension("exit-port")).unwrap().trim().parse().unwrap();
            let mut ended = std::net::TcpStream::connect((std::net::Ipv4Addr::LOCALHOST, exit_port)).unwrap();
            // The test writes a byte once it has accepted this connection.
            io::Read::read_exact(&mut ended, &mut [0]).unwrap();
            let port: u16 = std::env::var(TREE_READY).unwrap().parse().unwrap();
            drop(std::net::TcpStream::connect((std::net::Ipv4Addr::LOCALHOST, port)).unwrap());
            let lock = std::fs::OpenOptions::new().read(true).write(true).open(&lock).unwrap();
            lock.lock().unwrap();
            io::Write::write_all(&mut ended, &[1]).unwrap();
            return;
        }
        let ready = std::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = ready.local_addr().unwrap().port();
        let mut grandchild = tree_member_command("grandchild", &marker, &lock).env(TREE_READY, port.to_string()).spawn().unwrap();
        // The parent waits until the grandchild has connected to both listeners.
        drop(ready.accept().unwrap());
        let partial = marker.with_extension("partial");
        std::fs::write(&partial, grandchild.id().to_string()).unwrap();
        std::fs::rename(&partial, &marker).unwrap();
        let mut out = io::stdout().lock();
        while io::Write::write_all(&mut out, &[b'x'; 8192]).is_ok() {}
        let _ = grandchild.wait();
    }

    /// A process the child started holds both pipes when the run fails. Killing the child's process
    /// group (Unix) or job (Windows) closes its connection to the test. The child passes the output
    /// limit after the grandchild connects to both listeners and the marker is written. After the
    /// run, the test releases the lock. A surviving grandchild writes a byte before it closes its
    /// connection, and the test fails. A killed grandchild closes the connection without a byte.
    /// If an assertion fails, unwinding drops the lock file and the accepted connection. A
    /// surviving grandchild then finishes its lock wait or acknowledgment read and exits.
    #[cfg(any(unix, windows))]
    #[test]
    fn descendant_holding_the_pipes_ends_when_the_probe_fails() {
        let d = Scratch::new("tree");
        let marker = d.0.join("grandchild-pid");
        let lock_path = d.0.join("grandchild-lock");
        let lock = std::fs::File::create(&lock_path).unwrap();
        lock.lock().unwrap();
        // The grandchild's wait proves nothing on a file system that does not enforce the lock.
        // Both lock handles are writable: an exclusive lock on an NFS mount needs write access.
        let other = std::fs::OpenOptions::new().read(true).write(true).open(&lock_path).unwrap();
        assert!(matches!(other.try_lock(), Err(std::fs::TryLockError::WouldBlock)), "a second handle took the held lock");
        drop(other);
        let ended = std::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = ended.local_addr().unwrap().port();
        // The connection is accepted, and the grandchild told so, before the run can fail.
        let accepted = std::thread::spawn(move || {
            let (mut stream, _) = ended.accept().unwrap();
            io::Write::write_all(&mut stream, &[1]).unwrap();
            stream
        });
        let mut seen = Observed::default();
        // The timeout only bounds a broken run; the output limit ends a working one.
        let limits = RunLimits { max_output_bytes: 64 * 1024, timeout: Some(Duration::from_secs(60)) };
        // The grandchild reads the port of the connection it holds until it ends from this file.
        std::fs::write(marker.with_extension("exit-port"), port.to_string()).unwrap();
        let got = run(tree_member_command("parent", &marker, &lock_path), limits, &mut seen);
        assert!(matches!(got, Err(RunError::OutputLimit { .. })), "{got:?}");
        let pid: u32 = std::fs::read_to_string(&marker).expect("the parent wrote no marker").trim().parse().unwrap();
        let mut ended = accepted.join().unwrap();
        lock.unlock().unwrap();
        let mut byte = [0];
        // A killed grandchild's connection ends, or on Windows may be reset, without a byte.
        let read = ended.read(&mut byte).or_else(|e| match e.kind() {
            io::ErrorKind::ConnectionReset | io::ErrorKind::ConnectionAborted => Ok(0),
            _ => Err(e),
        });
        assert_eq!(read.unwrap(), 0, "grandchild {pid} survived the probe failure");
        assert!(seen.pipes_closed, "a pipe reader was left blocked on a pipe the grandchild holds");
    }
}
