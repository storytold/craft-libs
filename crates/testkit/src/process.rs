//! One bounded run of a child process, shared by the modules that start programs.
//!
//! [`run`] starts a [`Command`] with standard input connected to nothing and reads standard output
//! and standard error at the same time, each on its own thread, under [`RunLimits`]. When a stream
//! passes `max_output_bytes`, when `timeout` passes, or when reading fails, `run` attempts to kill
//! the child and gives it up to 2 seconds to exit. If reaping fails or that bound passes,
//! `run` returns [`RunError::Unreaped`] with the original error. It also waits up to 2 seconds for
//! the pipe readers to finish.
//! On Unix, readers still blocked after that stop and close their ends of the pipes.
//!
//! On Unix the child leads its own process group, and the whole group is signaled, including any
//! process it started that still holds the output pipes. A successful run waits until both output
//! pipes close and then for the direct child's exit status, so a descendant that keeps a pipe open
//! holds the run until the timeout, or without a timeout until that pipe closes. It leaves the other members of the child's group running. On
//! Windows the child and its descendants run in a Job Object: a failed run attempts to terminate
//! the job, and every run closes it when `run` returns, which ends any process still in it. A successful run
//! waits until both output pipes close and then for the direct child's exit status, not for every
//! process in the job. A process that escapes the job and holds an output pipe keeps that pipe's
//! reader blocked until it exits, which can be after `run` returned. While 64 or more such readers are blocked in one Windows
//! process, a run fails with `RunError::ReadersBusy` without starting the program. A reader of a
//! run that is still working does not count.

use std::fmt;
use std::io::{self, Read};
use std::process::{ChildStderr, ChildStdout, Command, ExitStatus, Output, Stdio};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
#[cfg(unix)]
use std::sync::atomic::Ordering;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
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
    /// How long the child may run, counted from its start. `None` waits for it without a limit.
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

/// Why a run failed. Cleanup attempts to kill and reap the child; `Unreaped` reports a failed reap.
#[derive(Debug)]
pub(crate) enum RunError {
    /// The timeout is too long to add to the current time. When `run` finds this before it starts
    /// the program, nothing was started. When it finds it just after the start, the child has been
    /// killed and reaped, unless cleanup returns `Unreaped`, and may already have run for a moment.
    InvalidTimeout(Duration),
    /// The program could not be started.
    Start(io::Error),
    /// The child ran past the timeout, or its exit was first seen after the deadline.
    Timeout(Duration),
    /// `stream` passed `limit` bytes.
    OutputLimit { stream: Stream, limit: usize },
    /// Reading a stream, starting a reader thread or waiting for the child failed.
    Read(io::Error),
    /// Too many pipe readers of earlier runs are still blocked, so the program was not started.
    #[cfg(any(windows, test))]
    ReadersBusy,
    /// The child could not be reaped within `REAP_GRACE`, or checking its exit failed.
    Unreaped { original: Box<RunError>, source: io::Error },
}

impl fmt::Display for RunError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidTimeout(timeout) => write!(f, "a timeout of {timeout:?} is too long to set a deadline"),
            Self::Start(source) => write!(f, "could not start the program: {source}"),
            Self::Timeout(timeout) => write!(f, "the child did not finish within {timeout:?} and was killed"),
            Self::OutputLimit { stream, limit } => write!(f, "the child wrote more than {limit} bytes to {stream} and was killed"),
            Self::Read(source) => write!(f, "could not read the child's output or exit status: {source}"),
            #[cfg(any(windows, test))]
            Self::ReadersBusy => f.write_str("too many pipe readers of earlier runs are still blocked, so the program was not started"),
            Self::Unreaped { original, source } => write!(f, "{original}; could not reap the child after attempting to kill it: {source}"),
        }
    }
}

impl std::error::Error for RunError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Start(source) | Self::Read(source) => Some(source),
            Self::Unreaped { original, .. } => Some(original.as_ref()),
            _ => None,
        }
    }
}

/// What a test can observe about one run.
#[derive(Debug, Default)]
pub(crate) struct Observed {
    /// The child's process id.
    pub(crate) pid: Option<u32>,
    /// Whether every pending pipe reader finished before the grace period of a failed run ended.
    pub(crate) pipes_closed: bool,
    /// Whether every pending pipe reader had stopped when a failed run returned, including readers
    /// stopped after the grace period.
    pub(crate) readers_stopped: bool,
    #[cfg(all(test, windows))]
    before_wait_for_exit: Option<fn(&mut Child)>,
    #[cfg(all(test, unix))]
    wait_readers: Option<WaitReaders>,
    #[cfg(test)]
    reap: Option<fn(&mut Child) -> io::Result<()>>,
    /// A reader pool and its limit that replace the process-wide one, on every platform.
    #[cfg(test)]
    slots: Option<(&'static ReaderSlots, usize)>,
}

/// A replacement for [`wait_readers`] that a test installs to control the reader waits.
#[cfg(all(test, unix))]
type WaitReaders = fn(&Receiver<StreamResult>, usize, Duration) -> usize;

/// How long a failed run waits for its pipe readers to finish after attempting to kill and reap
/// the child.
const PIPE_GRACE: Duration = Duration::from_secs(2);

/// The longest single wait for a reader result before the deadline is checked again.
const MAX_WAIT: Duration = Duration::from_secs(60 * 60);

/// How long a failed run waits for the child to exit after attempting to kill it.
const REAP_GRACE: Duration = Duration::from_secs(2);

/// How long a failed run waits for its pipe readers to stop after it asks them to.
#[cfg(unix)]
const READER_STOP: Duration = Duration::from_millis(500);

/// How often a Unix pipe reader checks whether it was asked to stop.
#[cfg(unix)]
const READER_POLL_MS: i64 = 20;

/// How many pipe readers may stay blocked after their runs returned, in one process on Windows.
#[cfg(windows)]
const MAX_BLOCKED_READERS: usize = 64;

/// The pipe readers on Windows that outlived their runs and are still blocked.
#[cfg(windows)]
static BLOCKED_READERS: ReaderSlots = ReaderSlots::new();

/// A count of the pipe readers that outlived their runs. On Windows a process that escapes the job
/// can keep a pipe open, and its reader stays blocked until that process exits. A reader counts
/// only from the moment its run returned without it, so runs that work normally never use up the
/// limit however many are in flight.
#[cfg(any(windows, test))]
#[derive(Debug)]
struct ReaderSlots {
    blocked: std::sync::Mutex<usize>,
}

#[cfg(any(windows, test))]
impl ReaderSlots {
    const fn new() -> Self {
        Self { blocked: std::sync::Mutex::new(0) }
    }

    /// Whether a run may start: fewer than `max` readers are blocked.
    fn admits(&self, max: usize) -> bool {
        *self.blocked.lock().unwrap_or_else(std::sync::PoisonError::into_inner) < max
    }
}

#[cfg(test)]
impl ReaderSlots {
    /// How many readers are counted now.
    fn blocked(&self) -> usize {
        *self.blocked.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

/// Where a reader is: reading for a run that waits for it, still blocked after its run returned,
/// or ended.
#[cfg(any(windows, test))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    Reading,
    Blocked,
    Ended,
}

/// What a pool knows about one reader.
#[cfg(any(windows, test))]
#[derive(Debug)]
struct ReaderState {
    pool: &'static ReaderSlots,
    phase: std::sync::Mutex<Phase>,
}

#[cfg(any(windows, test))]
impl ReaderState {
    /// The run returned. A reader that has not ended counts as blocked until it does.
    fn leave_behind(&self) {
        let mut blocked = self.pool.blocked.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut phase = self.phase.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if *phase == Phase::Reading {
            *phase = Phase::Blocked;
            *blocked += 1;
        }
    }

    /// The reader ended. It stops counting if its run had left it behind.
    fn end(&self) {
        let mut blocked = self.pool.blocked.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut phase = self.phase.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if *phase == Phase::Blocked {
            *blocked -= 1;
        }
        *phase = Phase::Ended;
    }
}

/// One pipe reader's hold on its pool, which ends when the reader drops it.
#[cfg(any(windows, test))]
struct ReaderSlot {
    state: Arc<ReaderState>,
}

#[cfg(any(windows, test))]
impl ReaderSlot {
    fn new(pool: &'static ReaderSlots) -> Self {
        Self { state: Arc::new(ReaderState { pool, phase: std::sync::Mutex::new(Phase::Reading) }) }
    }
}

#[cfg(any(windows, test))]
impl Drop for ReaderSlot {
    fn drop(&mut self) {
        self.state.end();
    }
}

/// The slot a reader holds while it runs: a counted [`ReaderSlot`] on Windows, nothing elsewhere.
/// Tests can count readers on every platform through [`Observed`].
#[cfg(any(windows, test))]
type Slot = Option<ReaderSlot>;
#[cfg(not(any(windows, test)))]
type Slot = ();

/// The readers one run started. When the run returns, those that have not ended count as blocked
/// until they do.
#[cfg(any(windows, test))]
struct RunReaders(Vec<Arc<ReaderState>>);

#[cfg(any(windows, test))]
impl RunReaders {
    fn new() -> Self {
        Self(Vec::new())
    }

    fn watch(&mut self, slot: &Slot) {
        self.0.extend(slot.iter().map(|slot| Arc::clone(&slot.state)));
    }
}

#[cfg(any(windows, test))]
impl Drop for RunReaders {
    fn drop(&mut self) {
        for state in &self.0 {
            state.leave_behind();
        }
    }
}

#[cfg(not(any(windows, test)))]
struct RunReaders;

#[cfg(not(any(windows, test)))]
impl RunReaders {
    fn new() -> Self {
        Self
    }

    fn watch(&mut self, _slot: &Slot) {}
}

/// Refuse the run with [`RunError::ReadersBusy`] when too many readers of earlier runs are still
/// blocked, otherwise reserve the two reader slots of the run.
#[cfg(any(windows, test))]
fn reserve_readers(_seen: &Observed) -> Result<(Slot, Slot), RunError> {
    #[cfg(windows)]
    let pool = Some((&BLOCKED_READERS, MAX_BLOCKED_READERS));
    #[cfg(not(windows))]
    let pool: Option<(&'static ReaderSlots, usize)> = None;
    #[cfg(test)]
    let pool = _seen.slots.or(pool);
    match pool {
        Some((pool, max)) if pool.admits(max) => Ok((Some(ReaderSlot::new(pool)), Some(ReaderSlot::new(pool)))),
        Some(_) => Err(RunError::ReadersBusy),
        None => Ok((None, None)),
    }
}

#[cfg(not(any(windows, test)))]
fn reserve_readers(_seen: &Observed) -> Result<(Slot, Slot), RunError> {
    Ok(((), ()))
}

enum ReadFail {
    Limit,
    Io(io::Error),
}

impl From<io::Error> for ReadFail {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}

type StreamResult = (Stream, Result<Vec<u8>, ReadFail>);

/// Runs `cmd` under `limits` and returns its exit status and output. The exit status is not
/// checked. The runner sets standard input, standard output and standard error, on Unix the
/// process group, and on Windows the creation flags: the Job Object wrapper starts the child
/// suspended and replaces any flags set on `cmd`, such as `CREATE_NO_WINDOW`. Every other setting
/// of `cmd` is kept.
///
/// A timeout too long to set a deadline when `run` is called returns
/// [`RunError::InvalidTimeout`] without starting the program. A timeout that still fits then but
/// no longer fits once the child has started returns the same error after the child is killed and
/// reaped, so the child may already have run for a moment. If cleanup cannot reap the child within
/// [`REAP_GRACE`] or checking its exit fails, [`RunError::Unreaped`] includes the original error.
pub(crate) fn run(mut cmd: Command, limits: RunLimits, seen: &mut Observed) -> Result<Output, RunError> {
    if let Some(timeout) = limits.timeout
        && Instant::now().checked_add(timeout).is_none()
    {
        return Err(RunError::InvalidTimeout(timeout));
    }
    let (stdout_slot, stderr_slot) = reserve_readers(seen)?;
    cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut cmd, 0);
    let mut child = spawn(cmd).map_err(RunError::Start)?;
    seen.pid = Some(child.id());
    // The timeout counts from the start of the child, not from the start of `spawn`'s retries.
    let deadline = match limits.timeout.map(|timeout| Instant::now().checked_add(timeout).ok_or(timeout)) {
        Some(Err(timeout)) => {
            let original = RunError::InvalidTimeout(timeout);
            return Err(match kill_and_reap(&mut child, seen) {
                Ok(()) => original,
                Err(source) => RunError::Unreaped { original: Box::new(original), source },
            });
        }
        Some(Ok(deadline)) => Some(deadline),
        None => None,
    };
    let (tx, rx) = mpsc::channel();
    let stop = Arc::new(AtomicBool::new(false));
    let mut started = RunReaders::new();
    started.watch(&stdout_slot);
    started.watch(&stderr_slot);
    let (stdout_pipe, stderr_pipe) = take_pipes(&mut child);
    #[cfg(unix)]
    let readers = Readers { rx: &rx, stop: &stop };
    #[cfg(not(unix))]
    let readers = Readers { rx: &rx };
    if let Err(source) = spawn_reader(stdout_slot, stdout_pipe, Stream::Stdout, limits.max_output_bytes, tx.clone(), &stop) {
        return abort(&mut child, &readers, 0, seen, RunError::Read(source));
    }
    if let Err(source) = spawn_reader(stderr_slot, stderr_pipe, Stream::Stderr, limits.max_output_bytes, tx, &stop) {
        return abort(&mut child, &readers, 1, seen, RunError::Read(source));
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
            Ok((stream, Err(ReadFail::Limit))) => {
                return abort(&mut child, &readers, pending, seen, RunError::OutputLimit { stream, limit: limits.max_output_bytes });
            }
            Ok((_, Err(ReadFail::Io(source)))) => return abort(&mut child, &readers, pending, seen, RunError::Read(source)),
            Err(RecvTimeoutError::Timeout) => return abort(&mut child, &readers, pending, seen, timeout()),
            Err(RecvTimeoutError::Disconnected) => {
                let source = io::Error::other("a pipe reader stopped without a result");
                return abort(&mut child, &readers, 0, seen, RunError::Read(source));
            }
        }
    }
    #[cfg(all(test, windows))]
    if let Some(before_wait) = seen.before_wait_for_exit {
        before_wait(&mut child);
    }
    let status = match wait_for_exit(&mut child, deadline) {
        Ok(status) => status,
        Err(e) => return abort(&mut child, &readers, 0, seen, e.map_or_else(timeout, RunError::Read)),
    };
    Ok(Output { status, stdout, stderr })
}

/// The next reader result, waiting until `deadline` or, without one, until a reader sends. Each
/// wait lasts at most [`MAX_WAIT`]: on Windows a wait of about 49.7 days or more never ends.
fn receive(rx: &Receiver<StreamResult>, deadline: Option<Instant>) -> Result<StreamResult, RecvTimeoutError> {
    let Some(deadline) = deadline else {
        return rx.recv().map_err(|_| RecvTimeoutError::Disconnected);
    };
    loop {
        match rx.recv_timeout(deadline.saturating_duration_since(Instant::now()).min(MAX_WAIT)) {
            Err(RecvTimeoutError::Timeout) if Instant::now() < deadline => {}
            received => return received,
        }
    }
}

/// Read `r` to its end, or stop with [`ReadFail::Limit`] once it holds more than `cap` bytes.
#[cfg(test)]
fn read_capped(mut r: impl Read, cap: usize) -> Result<Vec<u8>, ReadFail> {
    read_capped_with(cap, |buf| Ok(r.read(buf)?))
}

/// Like `read_capped`, reading each chunk with `read`. A [`ReadFail`] from `read` ends the read,
/// except an I/O error of kind `Interrupted`, which is retried.
fn read_capped_with(cap: usize, mut read: impl FnMut(&mut [u8]) -> Result<usize, ReadFail>) -> Result<Vec<u8>, ReadFail> {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        let n = match read(&mut chunk) {
            Ok(0) => return Ok(buf),
            Ok(n) => n,
            Err(ReadFail::Io(e)) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };
        if buf.len().saturating_add(n) > cap {
            return Err(ReadFail::Limit);
        }
        buf.extend_from_slice(&chunk[..n]);
    }
}

/// The pipe readers of one run: where they send their results, and the flag that asks them to stop.
struct Readers<'a> {
    rx: &'a Receiver<StreamResult>,
    #[cfg(unix)]
    stop: &'a Arc<AtomicBool>,
}

/// Read one pipe on its own thread and send the result with its stream. On Unix the reader waits
/// for data in short polls and stops, closing its end of the pipe, once `stop` is set. On Windows
/// terminating the job ends the processes holding the pipe. If termination fails, a reader can
/// remain blocked after its run returned, and it counts against the limit until it ends. The
/// reader drops `slot` when it ends.
fn spawn_reader(slot: Slot, pipe: Option<PipeOf>, stream: Stream, cap: usize, tx: Sender<StreamResult>, stop: &Arc<AtomicBool>) -> io::Result<()> {
    let Some(pipe) = pipe else {
        release(slot);
        let _ = tx.send((stream, Ok(Vec::new())));
        return Ok(());
    };
    #[cfg(unix)]
    let stop = Arc::clone(stop);
    #[cfg(not(unix))]
    let _ = stop;
    std::thread::Builder::new().name(format!("craft-testkit-process-{stream}")).spawn(move || {
        #[cfg(unix)]
        let got = read_capped_with(cap, |buf| {
            wait_readable(&pipe, &stop)?;
            rustix::io::read(&pipe, buf).map_err(|e| ReadFail::Io(e.into()))
        });
        #[cfg(not(unix))]
        let mut pipe = pipe;
        #[cfg(not(unix))]
        let got = read_capped_with(cap, |buf| Ok(pipe.read(buf)?));
        // Close this end and give up the slot before reporting, so a runner that sees every reader
        // stop knows the pipe is released and nothing is counted any more.
        drop(pipe);
        release(slot);
        let _ = tx.send((stream, got));
    })?;
    Ok(())
}

/// Give up a reader's slot.
fn release(_slot: Slot) {}

/// A child output pipe of either stream.
enum PipeOf {
    Stdout(ChildStdout),
    Stderr(ChildStderr),
}

impl Read for PipeOf {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match self {
            Self::Stdout(pipe) => pipe.read(buf),
            Self::Stderr(pipe) => pipe.read(buf),
        }
    }
}

#[cfg(unix)]
impl std::os::fd::AsFd for PipeOf {
    fn as_fd(&self) -> std::os::fd::BorrowedFd<'_> {
        match self {
            Self::Stdout(pipe) => pipe.as_fd(),
            Self::Stderr(pipe) => pipe.as_fd(),
        }
    }
}

/// Wait until `pipe` has data or has closed, checking `stop` between short polls.
#[cfg(unix)]
fn wait_readable(pipe: &PipeOf, stop: &AtomicBool) -> Result<(), ReadFail> {
    use rustix::event::{PollFd, PollFlags, Timespec, poll};
    // `tv_nsec` is 32 bits on some targets; 20 ms in nanoseconds fits either width.
    let pause = Timespec { tv_sec: 0, tv_nsec: (READER_POLL_MS * 1_000_000) as _ };
    loop {
        if stop.load(Ordering::Acquire) {
            return Err(ReadFail::Io(io::Error::other("the pipe reader was stopped after the child was killed")));
        }
        let mut fds = [PollFd::new(pipe, PollFlags::IN)];
        match poll(&mut fds, Some(&pause)) {
            Ok(0) | Err(rustix::io::Errno::INTR) => {}
            Ok(_) => return Ok(()),
            Err(e) => return Err(ReadFail::Io(e.into())),
        }
    }
}

/// Attempt to kill the child and reap it within [`REAP_GRACE`]. On Unix the child leads its own
/// process group, and the whole group is signaled. A process the child started that still holds
/// the output pipes receives the signal too. On Windows the child's job object is signaled for
/// termination, including descendants. The child must not have been reaped yet: on Unix its
/// process id, and with it the group id, can be reused after that.
fn kill_and_reap(child: &mut Child, _seen: &Observed) -> io::Result<()> {
    #[cfg(test)]
    if let Some(reap) = _seen.reap {
        return reap(child);
    }
    kill_and_reap_with_clock(child, Instant::now, child_exit, std::thread::sleep)
}

/// Like `kill_and_reap`, with a clock, exit check and pause supplied by the caller.
fn kill_and_reap_with_clock(
    child: &mut Child,
    mut now: impl FnMut() -> Instant,
    mut exit: impl FnMut(&mut Child) -> io::Result<Option<ExitStatus>>,
    pause: impl FnMut(Duration),
) -> io::Result<()> {
    #[cfg(unix)]
    let _ = rustix::process::kill_process_group(rustix::process::Pid::from_child(child), rustix::process::Signal::KILL);
    #[cfg(not(windows))]
    let _ = child.kill();
    #[cfg(windows)]
    let _ = child.start_kill();
    let deadline = now().checked_add(REAP_GRACE).unwrap_or_else(&mut now);
    match wait_for_exit_with_clock(child, Some(deadline), now, &mut exit, pause) {
        Ok(_) => Ok(()),
        Err(Some(error)) => Err(error),
        // The child can exit between the last look and the deadline check, so look once more
        // before reporting it as unreaped. On Unix this look also reaps it.
        Err(None) => match exit(child) {
            Ok(Some(_)) => Ok(()),
            Ok(None) => Err(io::Error::new(io::ErrorKind::TimedOut, "the child did not exit within the reap grace period")),
            Err(error) => Err(error),
        },
    }
}

/// Attempt to kill and reap the child, then wait up to [`PIPE_GRACE`] for the `pending` pipe readers.
/// On Unix, a process outside the child's group, such as one in another session, can still hold a
/// pipe; readers left after the grace period are asked to stop, and `abort` waits up to
/// `READER_STOP` for them, so they close their ends of the pipes. A failed reap returns `Unreaped`
/// with `e` after the reader cleanup.
fn abort(child: &mut Child, readers: &Readers<'_>, mut pending: usize, seen: &mut Observed, e: RunError) -> Result<Output, RunError> {
    let reaped = kill_and_reap(child, seen);
    let wait = wait_readers;
    #[cfg(all(test, unix))]
    let wait = seen.wait_readers.unwrap_or(wait);
    pending = wait(readers.rx, pending, PIPE_GRACE);
    seen.pipes_closed = pending == 0;
    #[cfg(unix)]
    if pending > 0 {
        readers.stop.store(true, Ordering::Release);
        pending = wait(readers.rx, pending, READER_STOP);
    }
    seen.readers_stopped = pending == 0;
    Err(match reaped {
        Ok(()) => e,
        Err(source) => RunError::Unreaped { original: Box::new(e), source },
    })
}

/// Wait up to `grace` for `pending` reader results, and return how many are still pending.
fn wait_readers(rx: &Receiver<StreamResult>, mut pending: usize, grace: Duration) -> usize {
    let until = Instant::now().checked_add(grace).unwrap_or_else(Instant::now);
    while pending > 0 {
        match rx.recv_timeout(until.saturating_duration_since(Instant::now())) {
            Ok(_) => pending -= 1,
            Err(RecvTimeoutError::Disconnected) => pending = 0,
            Err(RecvTimeoutError::Timeout) => break,
        }
    }
    pending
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
    wrapped.wrap(JobObject).wrap(KillOnDrop);
    // KillOnDrop sets the job's kill-on-close flag. Remove its outer child guard, whose Drop
    // calls kill() and waits without a deadline. The job still terminates its processes on close.
    wrapped.spawn().map(|child| child.into_inner())
}

fn take_pipes(child: &mut Child) -> (Option<PipeOf>, Option<PipeOf>) {
    #[cfg(not(windows))]
    let (stdout, stderr) = (child.stdout.take(), child.stderr.take());
    #[cfg(windows)]
    let (stdout, stderr) = (child.stdout().take(), child.stderr().take());
    (stdout.map(PipeOf::Stdout), stderr.map(PipeOf::Stderr))
}

/// The child's exit status, if it has exited, without reaping any other process.
#[cfg(not(windows))]
fn child_exit(child: &mut Child) -> io::Result<Option<ExitStatus>> {
    child.try_wait()
}

/// The child's exit status, if it has exited. `JobObjectChild::try_wait` in process-wrap 11 reports
/// an exit only once every process in the job has ended, so this asks the wrapper below it, which
/// passes the call to the child's own `try_wait`. `spawn` removes the outer `KillOnDrop` guard,
/// so the outer wrapper is the job.
#[cfg(windows)]
fn child_exit(child: &mut Child) -> io::Result<Option<ExitStatus>> {
    child.inner_mut().try_wait()
}

/// Wait for a child whose pipes have closed. Past `deadline` the error is `None`; a failed exit
/// check returns its error. The caller handles cleanup.
fn wait_for_exit(child: &mut Child, deadline: Option<Instant>) -> Result<ExitStatus, Option<io::Error>> {
    wait_for_exit_with_clock(child, deadline, Instant::now, child_exit, std::thread::sleep)
}

/// The deadline is checked before each look at the child. An exit seen after a clock sample that
/// was still before the deadline is a success, even when the deadline passes between that sample
/// and the look; an exit first looked for after a sample past the deadline is a timeout.
///
/// A sample is past the deadline when it compares greater. `checked_duration_since` does not decide
/// this: on Windows it returns zero instead of `None` for an instant later than the deadline by up
/// to the performance counter's resolution.
fn wait_for_exit_with_clock(
    child: &mut Child,
    deadline: Option<Instant>,
    mut now: impl FnMut() -> Instant,
    mut exit: impl FnMut(&mut Child) -> io::Result<Option<ExitStatus>>,
    mut sleep: impl FnMut(Duration),
) -> Result<ExitStatus, Option<io::Error>> {
    let mut pause = Duration::from_millis(1);
    loop {
        let sample = now();
        if deadline.is_some_and(|deadline| sample > deadline) {
            return Err(None);
        }
        let left = deadline.map(|deadline| deadline.saturating_duration_since(sample));
        match exit(child) {
            Ok(Some(status)) => return Ok(status),
            Ok(None) => {}
            Err(e) => return Err(Some(e)),
        }
        sleep(left.map_or(pause, |left| left.min(pause)));
        pause = (pause * 2).min(Duration::from_millis(50));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIMITS: RunLimits = RunLimits { max_output_bytes: 1024, timeout: Some(Duration::from_secs(60)) };

    #[test]
    fn reader_slots_stop_at_the_limit_and_come_back_when_dropped() {
        static POOL: ReaderSlots = ReaderSlots::new();
        let working = ReaderSlot::new(&POOL);
        assert_eq!(POOL.blocked(), 0, "a reader that its run waits for is not blocked");
        assert!(POOL.admits(1));
        let state = Arc::clone(&working.state);
        drop(working);
        state.leave_behind();
        assert_eq!(POOL.blocked(), 0, "a reader that ended before its run returned must never count");

        let (first, second) = (Some(ReaderSlot::new(&POOL)), Some(ReaderSlot::new(&POOL)));
        let mut run_readers = RunReaders::new();
        run_readers.watch(&first);
        run_readers.watch(&second);
        assert_eq!(POOL.blocked(), 0);
        drop(run_readers);
        assert_eq!(POOL.blocked(), 2, "a run that returns leaves its readers counted");
        assert!(!POOL.admits(2), "runs must be refused once the limit of blocked readers is reached");
        drop(first);
        assert!(POOL.admits(2), "an ended reader must stop counting");
        drop(second);
        assert_eq!(POOL.blocked(), 0);
    }

    /// The test binary listing no tests: a short run that writes a little output on every platform.
    fn list_nothing() -> Command {
        let mut command = Command::new(std::env::current_exe().unwrap());
        command.args(["--list", "no-test-has-this-name"]);
        command
    }

    #[test]
    fn a_run_refused_by_the_reader_limit_does_not_start_the_program() {
        static POOL: ReaderSlots = ReaderSlots::new();
        let blocked = ReaderSlot::new(&POOL);
        blocked.state.leave_behind();
        let mut seen = Observed { slots: Some((&POOL, 1)), ..Observed::default() };
        let refused = run(list_nothing(), LIMITS, &mut seen);
        assert!(matches!(refused, Err(RunError::ReadersBusy)), "{refused:?}");
        assert_eq!(seen.pid, None, "a refused run must not start the program");
        drop(blocked);
        let mut seen = Observed { slots: Some((&POOL, 1)), ..Observed::default() };
        run(list_nothing(), LIMITS, &mut seen).unwrap();
        assert!(seen.pid.is_some());
        assert_eq!(POOL.blocked(), 0, "a run whose readers ended must leave nothing counted");
    }

    #[cfg(unix)]
    #[test]
    fn a_run_holds_its_reader_slots_while_the_child_holds_its_pipes() {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;

        static POOL: ReaderSlots = ReaderSlots::new();
        let dir = tempfile::tempdir().unwrap();
        let (ready, go) = (dir.path().join("ready"), dir.path().join("go"));
        for fifo in [&ready, &go] {
            assert!(Command::new("mkfifo").arg(fifo).status().unwrap().success());
        }
        let mut command = sh(r#"echo ready > "$1"; read line < "$2""#);
        command.arg("sh").arg(&ready).arg(&go);
        let (finished, done) = mpsc::channel();
        std::thread::spawn(move || {
            let mut seen = Observed { slots: Some((&POOL, 1)), ..Observed::default() };
            let _ = finished.send(run(command, LIMITS, &mut seen).map(|out| out.status.success()));
        });
        // Both FIFOs are opened without blocking, so a run that ends early fails the test instead
        // of leaving it waiting.
        let nonblock = rustix::fs::OFlags::NONBLOCK.bits() as i32;
        let mut from_child = std::fs::OpenOptions::new().read(true).custom_flags(nonblock).open(&ready).unwrap();
        let mut line = Vec::new();
        while !line.ends_with(b"\n") {
            match done.try_recv() {
                Err(mpsc::TryRecvError::Empty) => {}
                ended => panic!("the run ended before the child was ready: {ended:?}"),
            }
            let mut chunk = [0u8; 16];
            match from_child.read(&mut chunk) {
                Ok(n) => line.extend_from_slice(&chunk[..n]),
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {}
                Err(e) => panic!("could not read the child's line: {e}"),
            }
            std::thread::yield_now();
        }
        // The child holds both pipes, so both readers are alive, and a second run is not refused.
        assert_eq!(POOL.blocked(), 0, "a reader whose run still waits for it must not count");
        let mut seen = Observed { slots: Some((&POOL, 1)), ..Observed::default() };
        run(list_nothing(), LIMITS, &mut seen).expect("a run must not be refused while another one works normally");
        let mut to_child = loop {
            match done.try_recv() {
                Err(mpsc::TryRecvError::Empty) => {}
                ended => panic!("the run ended before the child waited to be released: {ended:?}"),
            }
            match std::fs::OpenOptions::new().write(true).custom_flags(nonblock).open(&go) {
                Ok(file) => break file,
                Err(e) if e.raw_os_error() == Some(rustix::io::Errno::NXIO.raw_os_error()) => std::thread::yield_now(),
                Err(e) => panic!("could not open the release FIFO: {e}"),
            }
        };
        to_child.write_all(b"\n").unwrap();
        drop(to_child);
        assert!(done.recv().unwrap().unwrap());
        assert_eq!(POOL.blocked(), 0);
    }

    /// Run `script` with the platform's Unix shell.
    #[cfg(unix)]
    fn sh(script: &str) -> Command {
        let shell = if cfg!(target_os = "android") { "/system/bin/sh" } else { "/bin/sh" };
        let mut command = Command::new(shell);
        command.args(["-c", script]);
        command
    }

    #[cfg(unix)]
    #[test]
    fn held_descendant() {
        use std::os::unix::net::UnixStream;

        let Some(control) = std::env::var_os("CRAFT_TEST_PROCESS_CONTROL") else { return };
        let mut stream = UnixStream::connect(control).unwrap();
        let setup: Result<(), rustix::io::Errno> = if std::env::var_os("CRAFT_TEST_PROCESS_SESSION").is_some() {
            #[cfg(target_os = "linux")]
            {
                rustix::process::setsid().map(|_| ())
            }
            #[cfg(not(target_os = "linux"))]
            {
                Err(rustix::io::Errno::NOSYS)
            }
        } else {
            Ok(())
        };
        let ready = std::path::PathBuf::from(std::env::var_os("CRAFT_TEST_PROCESS_READY").unwrap());
        let status = match setup {
            Ok(()) => "ready\n".to_owned(),
            Err(error) => format!("setsid failed: {error}\n"),
        };
        std::fs::write(ready.with_extension("tmp"), status).unwrap();
        std::fs::rename(ready.with_extension("tmp"), ready).unwrap();
        if setup.is_ok() {
            let mut release = [0];
            let _ = stream.read(&mut release);
        }
    }

    #[cfg(unix)]
    fn held_descendant_command(directory: &std::path::Path, script: &str) -> (Command, std::os::unix::net::UnixListener) {
        use std::os::unix::net::UnixListener;

        let control = directory.join("control");
        let listener = UnixListener::bind(&control).unwrap();
        listener.set_nonblocking(true).unwrap();
        let mut command = sh(script);
        command.arg("sh").arg(std::env::current_exe().unwrap());
        command.current_dir(directory);
        command.env("CRAFT_TEST_PROCESS_CONTROL", control);
        command.env("CRAFT_TEST_PROCESS_READY", directory.join("ready"));
        (command, listener)
    }

    /// Whether a process with this id still exists, reaped or not. An unreaped child stays visible.
    #[cfg(unix)]
    fn process_exists(pid: u32) -> bool {
        Command::new("sh").arg("-c").arg(format!("kill -0 {pid} 2>/dev/null")).status().unwrap().success()
    }

    /// A child of `sh -c 'exit 0'` that has exited and is not reaped yet.
    #[cfg(all(
        unix,
        not(any(target_os = "horizon", target_os = "openbsd", target_os = "redox", target_os = "vita", target_os = "wasi", target_os = "cygwin"))
    ))]
    fn child_for_exit_observation() -> Child {
        use rustix::process::{Pid, WaitId, WaitIdOptions, waitid};
        let child = spawn(sh("exit 0")).unwrap();
        waitid(WaitId::Pid(Pid::from_child(&child)), WaitIdOptions::EXITED | WaitIdOptions::NOWAIT).unwrap();
        child
    }

    /// A child whose exit the test observes through a blocking wait.
    #[cfg(all(
        unix,
        any(target_os = "horizon", target_os = "openbsd", target_os = "redox", target_os = "vita", target_os = "wasi", target_os = "cygwin")
    ))]
    fn child_for_exit_observation() -> Child {
        spawn(sh("exit 0")).unwrap()
    }

    #[cfg(unix)]
    #[test]
    fn an_exit_observed_after_the_deadline_is_a_timeout() {
        let deadline = Instant::now();
        let observed = deadline + Duration::from_secs(1);
        #[cfg(not(any(
            target_os = "horizon",
            target_os = "openbsd",
            target_os = "redox",
            target_os = "vita",
            target_os = "wasi",
            target_os = "cygwin"
        )))]
        let exit = child_exit;
        #[cfg(any(target_os = "horizon", target_os = "openbsd", target_os = "redox", target_os = "vita", target_os = "wasi", target_os = "cygwin"))]
        let exit = |child: &mut Child| child.wait().map(Some);
        let mut child = child_for_exit_observation();
        let result = wait_for_exit_with_clock(&mut child, Some(deadline), || observed, exit, |_| panic!("the deadline already passed"));
        kill_and_reap(&mut child, &Observed::default()).unwrap();
        assert!(matches!(result, Err(None)), "{result:?}");
        assert!(
            wait_for_exit_with_clock(&mut child_for_exit_observation(), Some(deadline), || deadline, exit, |_| panic!("the child already exited"))
                .is_ok()
        );
    }

    #[test]
    fn abort_reports_a_failed_reap_and_preserves_the_original_error() {
        use std::cell::Cell;

        for kind in [io::ErrorKind::TimedOut, io::ErrorKind::PermissionDenied] {
            let mut command = Command::new(std::env::current_exe().unwrap());
            command.arg("--list").stdout(Stdio::null()).stderr(Stdio::null());
            let mut child = spawn(command).unwrap();
            let mut seen = Observed {
                reap: Some(if kind == io::ErrorKind::TimedOut {
                    |child| {
                        let start = Instant::now();
                        let time = Cell::new(start);
                        let mut checked = false;
                        let result = kill_and_reap_with_clock(
                            child,
                            || time.get(),
                            |_| {
                                checked = true;
                                Ok(None)
                            },
                            |_| time.set(start + REAP_GRACE + Duration::from_nanos(1)),
                        );
                        assert!(checked, "the exit check must report that the child is still running");
                        result
                    }
                } else {
                    |child| {
                        let time = Instant::now();
                        kill_and_reap_with_clock(
                            child,
                            || time,
                            |_| Err(io::Error::from(io::ErrorKind::PermissionDenied)),
                            |_| panic!("a failed exit check must return immediately"),
                        )
                    }
                }),
                ..Observed::default()
            };
            let (tx, rx) = mpsc::channel();
            tx.send((Stream::Stdout, Ok(Vec::new()))).unwrap();
            #[cfg(unix)]
            let stop = Arc::new(AtomicBool::new(false));
            #[cfg(unix)]
            let readers = Readers { rx: &rx, stop: &stop };
            #[cfg(not(unix))]
            let readers = Readers { rx: &rx };
            let original = RunError::Read(io::Error::new(io::ErrorKind::InvalidData, "original read failure"));
            let got = abort(&mut child, &readers, 1, &mut seen, original);
            child.wait().unwrap();
            let Err(RunError::Unreaped { original, source }) = got else { panic!("expected a reap failure: {got:?}") };
            assert_eq!(source.kind(), kind);
            assert!(
                matches!(*original, RunError::Read(ref error) if error.kind() == io::ErrorKind::InvalidData && error.to_string() == "original read failure")
            );
            assert!(seen.pipes_closed && seen.readers_stopped, "reader cleanup must finish even when reaping fails");
        }
    }

    #[test]
    fn a_child_that_exits_during_the_reap_grace_is_reaped_after_the_deadline() {
        use std::cell::Cell;

        let mut command = Command::new(std::env::current_exe().unwrap());
        command.arg("--list").stdout(Stdio::null()).stderr(Stdio::null());
        let mut child = spawn(command).unwrap();
        let start = Instant::now();
        let time = Cell::new(start);
        let mut looks = 0;
        let result = kill_and_reap_with_clock(
            &mut child,
            || time.get(),
            |child| {
                looks += 1;
                if looks == 1 { Ok(None) } else { child.wait().map(Some) }
            },
            // The child exits while the runner is paused, and the runner resumes past the deadline.
            |_| time.set(start + REAP_GRACE + Duration::from_nanos(1)),
        );
        let _ = child.wait();
        assert_eq!(looks, 2, "the exit must be checked once more after the deadline");
        assert!(result.is_ok(), "{result:?}");
    }

    #[cfg(windows)]
    #[test]
    fn windows_reap_deadline_does_not_wait_for_job_termination() {
        use process_wrap::std::ChildWrapper;
        use std::cell::Cell;
        use std::sync::atomic::Ordering;

        #[derive(Debug)]
        struct TerminatingJob {
            requested: Arc<AtomicBool>,
        }

        impl ChildWrapper for TerminatingJob {
            fn inner(&self) -> &dyn ChildWrapper {
                self
            }

            fn inner_mut(&mut self) -> &mut dyn ChildWrapper {
                self
            }

            fn into_inner(self: Box<Self>) -> Box<dyn ChildWrapper> {
                self
            }

            fn start_kill(&mut self) -> io::Result<()> {
                self.requested.store(true, Ordering::Relaxed);
                Ok(())
            }

            fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
                assert!(self.requested.load(Ordering::Relaxed));
                Ok(None)
            }

            fn wait(&mut self) -> io::Result<ExitStatus> {
                panic!("job termination must be polled under the reap deadline");
            }
        }

        let requested = Arc::new(AtomicBool::new(false));
        let mut child: Child = Box::new(TerminatingJob { requested: Arc::clone(&requested) });
        let start = Instant::now();
        let time = Cell::new(start);
        let mut checked = false;
        let result = kill_and_reap_with_clock(
            &mut child,
            || time.get(),
            |child| {
                checked = true;
                child.try_wait()
            },
            |_| time.set(start + REAP_GRACE + Duration::from_nanos(1)),
        );
        assert!(requested.load(Ordering::Relaxed));
        assert!(checked);
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::TimedOut);
    }

    #[test]
    fn output_is_read_up_to_the_limit() {
        assert_eq!(read_capped(&[7u8; 100][..], 100).ok(), Some(vec![7u8; 100]));
        assert!(matches!(read_capped(&[7u8; 101][..], 100), Err(ReadFail::Limit)));
        assert_eq!(read_capped(&[][..], 0).ok(), Some(Vec::new()));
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
        let directory = tempfile::tempdir().unwrap();
        let (command, held) = held_descendant_command(
            directory.path(),
            "(\"$1\" --exact process::tests::held_descendant --nocapture; \
             [ -f ready ] || printf 'helper failed\\n' > ready) </dev/null >/dev/null 2>&1 & \
             while [ ! -f ready ]; do :; done; \
             read ready < ready; [ \"$ready\" = ready ] || exit 2; printf 'ready\\n'",
        );
        let mut seen = Observed::default();
        let limits = RunLimits { max_output_bytes: 1024, timeout: None };
        let got = run(command, limits, &mut seen);
        let (mut held, _) = held.accept().expect("the descendant connected before the child exited");
        held.set_nonblocking(true).unwrap();
        let running = matches!(held.read(&mut [0]), Err(error) if error.kind() == io::ErrorKind::WouldBlock);
        drop(held);
        let out = got.unwrap();
        assert!(out.status.success());
        assert_eq!(out.stdout, b"ready\n");
        assert!(running, "the descendant must still be running when run returns");
    }

    /// On Windows, a descendant still running when a successful run returns ends when `run` closes
    /// the job.
    #[cfg(windows)]
    #[test]
    fn a_successful_run_ends_the_descendants_left_in_the_job() {
        use std::io::{BufRead, BufReader, Write};
        use std::net::TcpListener;
        use std::path::PathBuf;

        let directory = tempfile::tempdir().unwrap();
        let ready = directory.path().join("ready");
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let port = listener.local_addr().unwrap().port();
        let powershell = PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join("System32/WindowsPowerShell/v1.0/powershell.exe");
        let script = r#"
$ErrorActionPreference = 'Stop'
$descendant = @'
$ErrorActionPreference = 'Stop'
$client = [Net.Sockets.TcpClient]::new('127.0.0.1', [int]$env:CRAFT_TEST_PROCESS_PORT)
$stream = $client.GetStream()
$writer = [IO.StreamWriter]::new($stream)
$writer.AutoFlush = $true
$writer.WriteLine($PID)
if ($stream.ReadByte() -ne 1) { exit 42 }
[IO.File]::WriteAllText($env:CRAFT_TEST_PROCESS_READY, 'ready')
$null = $stream.ReadByte()
exit 42
'@
$encoded = [Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($descendant))
$started = Start-Process -FilePath $env:CRAFT_TEST_PROCESS_POWERSHELL -ArgumentList '-NoLogo','-NoProfile','-NonInteractive','-EncodedCommand',$encoded -WindowStyle Hidden -PassThru
while (-not [IO.File]::Exists($env:CRAFT_TEST_PROCESS_READY)) {
    if ($started.HasExited) { exit 3 }
    [Threading.Thread]::Yield() | Out-Null
}
'started'
"#;
        let mut command = Command::new(&powershell);
        command.args(["-NoLogo", "-NoProfile", "-NonInteractive", "-Command", script]);
        command.env("CRAFT_TEST_PROCESS_READY", &ready);
        command.env("CRAFT_TEST_PROCESS_PORT", port.to_string());
        command.env("CRAFT_TEST_PROCESS_POWERSHELL", &powershell);
        let running = std::thread::spawn(move || {
            let mut seen = Observed {
                before_wait_for_exit: Some(|child| {
                    // The descendant stays blocked on the socket while the direct child exits.
                    let status = child.inner_mut().wait().unwrap();
                    assert!(status.success(), "the direct child failed before run waited for it: {status:?}");
                    assert!(child_exit(child).unwrap().is_some(), "run waited on the descendant");
                }),
                ..Observed::default()
            };
            run(command, RunLimits { max_output_bytes: 1024, timeout: None }, &mut seen)
        });
        let (mut held, _) = loop {
            match listener.accept() {
                Ok(connection) => break connection,
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                    if running.is_finished() {
                        panic!("the child exited before connecting: {:?}", running.join().unwrap());
                    }
                    std::thread::yield_now();
                }
                Err(error) => panic!("could not accept the descendant: {error}"),
            }
        };
        // On Windows an accepted socket inherits the listener's non-blocking mode.
        held.set_nonblocking(false).unwrap();
        let mut pid = String::new();
        BufReader::new(&held).read_line(&mut pid).unwrap();
        let pid: u32 = pid.trim().parse().unwrap();
        let check = format!(
            "$ErrorActionPreference = 'Stop'; $p = [Diagnostics.Process]::GetProcessById({pid}); $null = $p.Handle; 'ready'; $p.WaitForExit(); if ($null -eq $p.ExitCode -or $p.ExitCode -eq 42) {{ exit 1 }}; exit 0"
        );
        let mut watcher =
            Command::new(&powershell).args(["-NoLogo", "-NoProfile", "-NonInteractive", "-Command", &check]).stdout(Stdio::piped()).spawn().unwrap();
        let mut ready = String::new();
        BufReader::new(watcher.stdout.take().unwrap()).read_line(&mut ready).unwrap();
        assert_eq!(ready.trim(), "ready");
        held.write_all(&[1]).unwrap();
        let got = running.join();
        drop(held);
        let gone = watcher.wait().unwrap();
        let out = got.unwrap().unwrap();
        assert!(out.status.success(), "{out:?}");
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "started");
        assert!(gone.success(), "descendant {pid} was still running after the successful run returned");
    }

    #[cfg(windows)]
    #[test]
    fn windows_descendants_release_the_output_pipes_after_abort() {
        use std::io::Write;
        use std::net::TcpListener;
        use std::path::PathBuf;

        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        let directory = std::env::temp_dir().join(format!("craft-testkit-process-windows-descendant-{}-{nanos:x}", std::process::id()));
        std::fs::create_dir(&directory).unwrap();
        let ready = directory.join("ready");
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
$child = @'
$ErrorActionPreference = 'Stop'
try {
$client = [Net.Sockets.TcpClient]::new('127.0.0.1', [int]$env:CRAFT_TEST_ORACLE_PORT)
$stream = $client.GetStream()
$stream.WriteByte(1)
$null = $stream.ReadByte()
[IO.File]::WriteAllText($env:CRAFT_TEST_ORACLE_READY, 'ready')
$null = $stream.ReadByte()
} catch {
    exit 1
}
'@
$encoded = [Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($child))
$info = [Diagnostics.ProcessStartInfo]::new()
$info.FileName = $env:CRAFT_TEST_ORACLE_POWERSHELL
$info.Arguments = '-NoLogo -NoProfile -NonInteractive -EncodedCommand ' + $encoded
$info.UseShellExecute = $false
try { $descendant = [Diagnostics.Process]::Start($info) } catch { exit 4 }
while (-not [IO.File]::Exists($env:CRAFT_TEST_ORACLE_READY)) {
    if ($descendant.HasExited) { exit 3 }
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
        // The handshake and the output overflow drive the test. The timeout only ends a run that
        // stopped enforcing the output limit, which would otherwise wait on the held pipes.
        let got = run(command, LIMITS, &mut seen);
        let mut held = rx.try_recv().expect("the descendant connected before the output limit");
        let _ = held.write_all(&[1]);
        drop(held);
        let _ = std::fs::remove_dir_all(&directory);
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

    /// A process the child started in its own session keeps the pipes open after the child's group
    /// is killed. After the stop request, the readers stop and close their ends of the pipes. A
    /// reader that is still blocked when its run returns counts against the reader limit until the
    /// process lets go.
    #[cfg(target_os = "linux")]
    #[test]
    fn readers_stop_when_a_process_in_another_session_holds_the_pipes() {
        let start = |directory: &std::path::Path| {
            let (mut command, held) = held_descendant_command(
                directory,
                "(\"$1\" --exact process::tests::held_descendant --nocapture; \
                 [ -f ready ] || printf 'helper failed\\n' > ready) & \
                 while [ ! -f ready ]; do :; done; \
                 read ready < ready; [ \"$ready\" = ready ] || { printf '%s\\n' \"$ready\" >&2; exit 2; }; exec yes",
            );
            command.env("CRAFT_TEST_PROCESS_SESSION", "1");
            (command, held)
        };
        let directory = tempfile::tempdir().unwrap();
        let (command, held) = start(directory.path());
        let mut seen = Observed {
            wait_readers: Some(|rx, pending, grace| {
                assert_eq!(pending, 1, "the stderr reader must still be pending");
                if grace == PIPE_GRACE {
                    assert!(matches!(rx.try_recv(), Err(mpsc::TryRecvError::Empty)), "the descendant must still hold stderr open");
                    return pending;
                }
                wait_readers(rx, pending, grace)
            }),
            ..Observed::default()
        };
        let got = run(command, RunLimits { max_output_bytes: 1024, timeout: None }, &mut seen);
        drop(held.accept().expect("the descendant connected before the output limit"));
        assert!(matches!(got, Err(RunError::OutputLimit { .. })), "{got:?}");
        assert!(!seen.pipes_closed, "the process in another session should still hold the pipes");
        assert!(seen.readers_stopped, "a pipe reader stayed blocked after the stop request");

        // Another run reports its readers as finished without waiting, so it returns with the
        // stderr reader blocked and never asks it to stop.
        static POOL: ReaderSlots = ReaderSlots::new();
        let directory = tempfile::tempdir().unwrap();
        let (command, held) = start(directory.path());
        let mut seen = Observed { wait_readers: Some(|_, _, _| 0), slots: Some((&POOL, 1)), ..Observed::default() };
        let got = run(command, RunLimits { max_output_bytes: 1024, timeout: None }, &mut seen);
        assert!(matches!(got, Err(RunError::OutputLimit { .. })), "{got:?}");
        assert_eq!(POOL.blocked(), 1, "the reader the run left behind must count");
        assert!(!POOL.admits(1), "a run must be refused while the limit of blocked readers is reached");
        drop(held.accept().expect("the descendant connected before the output limit"));
        let until = Instant::now() + Duration::from_secs(30);
        while POOL.blocked() > 0 {
            assert!(Instant::now() < until, "the reader did not end after the process let go of the pipe");
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(POOL.admits(1), "a reader that ended must stop counting");
    }
}
