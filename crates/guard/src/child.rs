//! The parent's side: running a child process within limits. No other file starts a process.

use std::io::{self, BufRead as _, BufReader, Read, Write};
use std::process::{Child, ChildStdout, Command, ExitStatus, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, sync_channel};
use std::time::{Duration, Instant};

use crate::budget::Machine;
use crate::gb;
use crate::process::size;
use crate::record::{Record, read_record};
use crate::worker::{TOO_BIG, VARIABLE};

/// The time between two looks at the child.
const LOOK: Duration = Duration::from_millis(100);
/// The time that the child's last lines have to arrive after it has ended.
const LAST_LINES: Duration = Duration::from_secs(2);
/// Lines or records that wait to be read. A child that writes faster has to wait. Records take at most
/// 4 MiB here.
const WAITING: usize = 64;
/// The longest line that is kept, in bytes.
const LONGEST: u64 = 4096;

/// What a child may use.
#[derive(Clone, Copy, Debug)]
#[non_exhaustive]
pub struct Limits {
    /// The longest time that the child may run.
    pub time: Duration,
    /// The longest time in which the child may give nothing.
    pub quiet: Duration,
    /// The most memory that the process may use, in bytes.
    pub process: u64,
    /// The most that the child may put on its device.
    pub device: u64,
    /// The most that the computer's free memory may drop while the child runs. A driver takes memory
    /// that is not counted as the process's own, and it shows only here.
    pub computer: u64,
    /// Reads the computer's memory. Tests put a fixed answer here.
    pub machine: fn() -> Option<Machine>,
}

impl Limits {
    /// Limits for a child that puts nothing on a device: `time` for all of it and for each time in which it gives
    /// nothing, and `process` bytes of memory. The drop of the computer's free memory has no limit of its own.
    pub fn new(time: Duration, process: u64) -> Self {
        Self { time, quiet: time, process, device: 0, computer: u64::MAX, machine: Machine::read }
    }
}

/// How a child ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum End {
    /// The child ended by itself, with this code if it has one.
    Exit(Option<i32>),
    /// This signal of a Unix system ended the child, for example after an abort.
    Signal(i32),
    /// The child was ended after its time.
    TimeUp,
    /// The child was ended because it gave nothing for too long.
    Quiet,
    /// The child was ended because the caller asked for it.
    Stopped,
    /// The child was ended because it used this many bytes.
    TooBig(u64),
    /// The child was ended because the computer's free memory dropped by this many bytes.
    Dropped(u64),
    /// The child was ended because the computer had only this many bytes free.
    LittleFree(u64),
}

impl End {
    /// Why the child was ended. `None` when it ended by itself or the caller stopped it.
    pub fn reason(self, limits: &Limits) -> Option<String> {
        match self {
            Self::Exit(_) | Self::Signal(_) | Self::Stopped => None,
            Self::TimeUp => Some(format!("it did not end within {} s", limits.time.as_secs())),
            Self::Quiet => Some(format!("it did not move on for {} s", limits.quiet.as_secs())),
            Self::TooBig(bytes) => Some(format!("it used {} of memory", gb(bytes))),
            Self::Dropped(bytes) => Some(format!("the computer's free memory dropped by {}", gb(bytes))),
            Self::LittleFree(bytes) => Some(format!("the computer had only {} of free memory", gb(bytes))),
        }
    }
}

/// Writes what the child gets.
pub type Input = Box<dyn FnOnce(&mut dyn Write) -> io::Result<()> + Send>;

/// Runs `command` and gives each line that it prints to `line`. The limits are those of [`work`]. An error means that
/// the child could not be started or watched, and it does not run any more then.
pub fn run(command: &mut Command, limits: &Limits, mut line: impl FnMut(&str)) -> io::Result<End> {
    let nothing: Input = Box::new(|_| Ok(()));
    supervise(command, limits, &|| false, nothing, read_lines, |text: String| line(&text))
}

/// Runs `command`, a program that calls [`Worker::enter_with`](crate::Worker::enter_with). It gets
/// `input`, and each record that it gives goes to `record`.
///
/// The child is measured ten times a second, and ended when it goes over a limit or when `stop` gives `true`.
/// On Windows a job object holds the process to its memory limit too. An error is one of [`run`].
pub fn work(command: &mut Command, limits: &Limits, stop: &dyn Fn() -> bool, input: Input, record: impl FnMut(Record)) -> io::Result<End> {
    supervise(command, limits, stop, input, read_records, record)
}

fn supervise<T: Send + 'static>(
    command: &mut Command,
    limits: &Limits,
    stop: &dyn Fn() -> bool,
    input: Input,
    read: impl FnOnce(ChildStdout, &SyncSender<T>) + Send + 'static,
    mut take: impl FnMut(T),
) -> io::Result<End> {
    let before = (limits.machine)();
    let start = Instant::now();
    command.env(VARIABLE, format!("{} {}", limits.process, limits.device));
    let mut running = Running(command.stdin(Stdio::piped()).stdout(Stdio::piped()).spawn()?);
    let child = &mut running.0;
    #[cfg(windows)]
    let _job = craft_win32::job::MemoryJob::around(child, limits.process)?;
    let (sender, given) = sync_channel(WAITING);
    // The child's input stays open until this function returns, and a worker ends when it closes. The
    // thread waits for `_open` to go away.
    let (_open, ended) = sync_channel::<()>(1);
    let (to, from, time) = (child.stdin.take(), child.stdout.take(), limits.time);
    // A worker waits for the first byte, so it does nothing before the job object holds it. Other
    // programs can end without reading it. A child that is ended breaks the pipe, which ends the write.
    let writer = std::thread::Builder::new().spawn(move || {
        if let Some(mut to) = to {
            let _ = to.write_all(b"\n").and_then(|()| input(&mut to)).and_then(|()| to.flush());
            let _ = ended.recv_timeout(time);
        }
    });
    let reader = std::thread::Builder::new().spawn(move || from.map(|from| read(from, &sender)));
    writer.and(reader).and_then(|_| watch(child, &given, limits, stop, before, start, &mut take))
}

/// A child that is ended when this goes away, also when the caller's code panics.
struct Running(Child);

impl Drop for Running {
    /// A child that the system cannot end is left behind after a second. One that has ended stays as it is.
    fn drop(&mut self) {
        let _ = self.0.kill();
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(1) && matches!(self.0.try_wait(), Ok(None)) {
            std::thread::sleep(LOOK);
        }
    }
}

fn watch<T>(
    child: &mut Child,
    given: &Receiver<T>,
    limits: &Limits,
    stop: &dyn Fn() -> bool,
    before: Option<Machine>,
    start: Instant,
    take: &mut impl FnMut(T),
) -> io::Result<End> {
    let mut looked: Option<Instant> = None;
    let mut heard = start;
    let mut open = true;
    loop {
        if stop() {
            return Ok(End::Stopped);
        }
        if start.elapsed() > limits.time {
            return Ok(End::TimeUp);
        }
        // a child that prints without a pause is looked at as often as a silent one
        if looked.is_none_or(|at| at.elapsed() >= LOOK) {
            looked = Some(Instant::now());
            if let Some(end) = over(child.id(), limits, before) {
                return Ok(end);
            }
            if let Some(status) = child.try_wait()? {
                last(given, take);
                return Ok(match (status.code(), signal(status)) {
                    (Some(TOO_BIG), _) => End::TooBig(limits.process),
                    (None, Some(signal)) => End::Signal(signal),
                    (code, _) => End::Exit(code),
                });
            }
        }
        if heard.elapsed() > limits.quiet {
            return Ok(End::Quiet);
        }
        if !open {
            std::thread::sleep(LOOK);
            continue;
        }
        match given.recv_timeout(LOOK) {
            Ok(item) => {
                take(item);
                heard = Instant::now();
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => open = false,
        }
    }
}

/// The signal that ended a child. Windows has none.
fn signal(status: ExitStatus) -> Option<i32> {
    #[cfg(unix)]
    return std::os::unix::process::ExitStatusExt::signal(&status);
    #[cfg(not(unix))]
    {
        let _ = status;
        None
    }
}

/// Whether the child or the computer is past a limit.
fn over(id: u32, limits: &Limits, before: Option<Machine>) -> Option<End> {
    if let Some(bytes) = size(id).filter(|bytes| *bytes > limits.process) {
        return Some(End::TooBig(bytes));
    }
    let (before, now) = (before?, (limits.machine)()?);
    if now.free < now.floor() {
        return Some(End::LittleFree(now.free));
    }
    let taken = before.free.saturating_sub(now.free);
    (taken > limits.computer).then_some(End::Dropped(taken))
}

/// Takes what the child gave before it ended.
fn last<T>(given: &Receiver<T>, take: &mut impl FnMut(T)) {
    let start = Instant::now();
    while start.elapsed() < LAST_LINES {
        match given.recv_timeout(LOOK) {
            Ok(item) => take(item),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

fn read_lines(output: impl Read, lines: &SyncSender<String>) {
    let mut output = BufReader::new(output);
    let mut bytes = Vec::new();
    // ends with the child, whose output it reads
    while let Ok(1..) = output.by_ref().take(LONGEST).read_until(b'\n', &mut bytes) {
        let text = String::from_utf8_lossy(&bytes).trim_end().to_owned();
        bytes.clear();
        if lines.send(text).is_err() {
            return;
        }
    }
}

fn read_records(output: impl Read, records: &SyncSender<Record>) {
    let mut output = BufReader::new(output);
    // ends with the child, whose output it reads
    while let Some(record) = read_record(&mut output) {
        if records.send(record).is_err() {
            return;
        }
    }
}

/// What a short helper program prints, at most 64 KB of it. `None` when it fails or takes longer than
/// five seconds.
pub fn capture(command: &mut Command) -> Option<String> {
    const MOST: usize = 64 << 10;
    let limits = Limits::new(Duration::from_secs(5), 500_000_000);
    let mut text = String::new();
    let end = run(command.stderr(Stdio::null()), &limits, |line| {
        if text.len() < MOST {
            text.push_str(line);
            text.push('\n');
        }
    });
    (matches!(end, Ok(End::Exit(Some(0)))) && !text.trim().is_empty()).then(|| text.trim().to_owned())
}

#[cfg(test)]
#[cfg(unix)]
mod tests {
    use super::*;

    fn limits() -> Limits {
        Limits { machine: || None, ..Limits::new(Duration::from_secs(30), u64::MAX) }
    }

    #[test]
    fn the_words_of_a_helper_are_captured_only_when_it_succeeds() {
        let says = |script: &str| capture(Command::new("sh").args(["-c", script]));
        assert_eq!(says("echo ' one'; echo two").as_deref(), Some("one\ntwo"));
        assert_eq!(says("echo one; exit 1"), None);
        assert_eq!(says("true"), None);
    }

    #[test]
    fn a_child_that_a_signal_ended_tells_which_one() {
        let end = |script: &str| run(Command::new("sh").args(["-c", script]), &limits(), |_| {}).unwrap();
        assert_eq!(end("kill -6 $$"), End::Signal(6));
        assert_eq!(end("exit 3"), End::Exit(Some(3)));
    }

    #[test]
    fn a_child_ends_when_the_code_that_takes_its_lines_panics() {
        let limits = limits();
        let mut id = 0;
        let read = std::panic::AssertUnwindSafe(|| {
            run(Command::new("sh").args(["-c", "echo $$; exec sleep 60"]), &limits, |line| {
                id = line.parse().unwrap();
                assert_eq!(id, 0, "this fails");
            })
        });
        assert!(std::panic::catch_unwind(read).is_err());
        assert!(id > 0);
        assert_eq!(size(id), None, "the child must be gone");
    }
}
