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

/// Runs a worker that calls [`Worker::enter`](crate::Worker::enter) and gives each line it prints to `line`.
/// Use [`capture`] for an ordinary program that reads its input to the end. The limits are those of [`work`].
/// An error means that the child could not be started or watched, or that reading its output failed and it
/// exited successfully. The child is no longer running when this returns an error.
pub fn run(command: &mut Command, limits: &Limits, mut line: impl FnMut(&str)) -> io::Result<End> {
    supervise(command, limits, &|| false, Some(Box::new(|_| Ok(()))), read_lines, |text: String| line(&text))
}

/// Runs `command`, a program that calls [`Worker::enter_with`](crate::Worker::enter_with). It gets
/// `input`, and each record that it gives goes to `record`.
///
/// The child is measured ten times a second, and ended when it goes over a limit or when `stop` gives `true`.
/// On Windows a job object holds the process to its memory limit too. Errors are reported as in [`run`].
/// An input error is reported if the child is still running or exited successfully.
///
/// The worker must not leave behind a process that keeps its standard output open. The thread that reads
/// that output ends only when the last process holding it open closes it or exits.
pub fn work(command: &mut Command, limits: &Limits, stop: &dyn Fn() -> bool, input: Input, record: impl FnMut(Record)) -> io::Result<End> {
    supervise(command, limits, stop, Some(input), read_records, record)
}

fn supervise<T: Send + 'static>(
    command: &mut Command,
    limits: &Limits,
    stop: &dyn Fn() -> bool,
    input: Option<Input>,
    read: impl FnOnce(ChildStdout, &SyncSender<T>) -> io::Result<()> + Send + 'static,
    mut take: impl FnMut(T),
) -> io::Result<End> {
    let before = (limits.machine)();
    let start = Instant::now();
    let stdin = if input.is_some() {
        command.env(VARIABLE, format!("{} {}", limits.process, limits.device));
        Stdio::piped()
    } else {
        Stdio::null()
    };
    let mut running = Running(command.stdin(stdin).stdout(Stdio::piped()).spawn()?);
    let child = &mut running.0;
    #[cfg(windows)]
    let _job = craft_win32::job::MemoryJob::around(child, limits.process)?;
    let (sender, given) = sync_channel(WAITING);
    let (failed, input_errors) = sync_channel(1);
    let (bad_output, output_errors) = sync_channel(1);
    // The child's input stays open until this function returns, and a worker ends when it closes. The
    // thread waits for `_open` to go away.
    let (_open, ended) = sync_channel::<()>(1);
    let (to, from) = (child.stdin.take(), child.stdout.take());
    // A worker waits for the first byte, so it does nothing before the job object holds it. Other
    // programs can end without reading it. A child that is ended breaks the pipe, which ends the write.
    if let (Some(mut to), Some(input)) = (to, input) {
        std::thread::Builder::new().spawn(move || {
            let result = to.write_all(b"\n").and_then(|()| input(&mut to)).and_then(|()| to.flush());
            if let Err(e) = result
                && e.kind() != io::ErrorKind::BrokenPipe
            {
                let _ = failed.send(e);
            }
            // closed at the end of the time, it would end the worker before the guard does
            let _ = ended.recv();
        })?;
    }
    std::thread::Builder::new().spawn(move || {
        // Report a read error before the output channel closes.
        if let Some(from) = from
            && let Err(e) = read(from, &sender)
        {
            let _ = bad_output.send(e);
        }
    })?;
    let end = watch(child, &Pipes { given, input_errors }, limits, stop, before, start, &mut take)?;
    if end == End::Exit(Some(0))
        && let Ok(e) = output_errors.try_recv()
    {
        return Err(e);
    }
    Ok(end)
}

struct Pipes<T> {
    given: Receiver<T>,
    input_errors: Receiver<io::Error>,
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
    pipes: &Pipes<T>,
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
        let input_error = pipes.input_errors.try_recv().ok();
        let time_up = start.elapsed() > limits.time;
        let quiet = heard.elapsed() > limits.quiet;
        // a child that prints without a pause is looked at as often as a silent one
        let look = looked.is_none_or(|at| at.elapsed() >= LOOK);
        if (look || time_up || quiet || input_error.is_some())
            && let Some(status) = child.try_wait()?
        {
            last(&pipes.given, take);
            let end = match (status.code(), signal(status)) {
                (Some(TOO_BIG), _) => End::TooBig(limits.process),
                (None, Some(signal)) => End::Signal(signal),
                (code, _) => End::Exit(code),
            };
            if end == End::Exit(Some(0))
                && let Some(e) = input_error.or_else(|| pipes.input_errors.try_recv().ok())
            {
                return Err(e);
            }
            return Ok(end);
        }
        if let Some(e) = input_error {
            return Err(e);
        }
        if time_up {
            return Ok(End::TimeUp);
        }
        if look {
            looked = Some(Instant::now());
            if let Some(end) = over(child.id(), limits, before) {
                return Ok(end);
            }
        }
        if quiet {
            return Ok(End::Quiet);
        }
        if !open {
            std::thread::sleep(LOOK);
            continue;
        }
        match pipes.given.recv_timeout(LOOK) {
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
    let now = (limits.machine)()?;
    if now.free < now.floor() {
        return Some(End::LittleFree(now.free));
    }
    let taken = before?.free.saturating_sub(now.free);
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

fn read_lines(output: impl Read, lines: &SyncSender<String>) -> io::Result<()> {
    let mut output = BufReader::new(output);
    let mut bytes = Vec::new();
    // ends with the child, whose output it reads
    while let 1.. = output.by_ref().take(LONGEST).read_until(b'\n', &mut bytes)? {
        let text = String::from_utf8_lossy(&bytes).trim_end().to_owned();
        bytes.clear();
        if lines.send(text).is_err() {
            break;
        }
    }
    Ok(())
}

fn read_records(output: impl Read, records: &SyncSender<Record>) -> io::Result<()> {
    let mut output = BufReader::new(output);
    // ends with the child, whose output it reads
    while let Some(record) = read_record(&mut output)? {
        if records.send(record).is_err() {
            break;
        }
    }
    Ok(())
}

/// Returns up to 64 KiB of a short helper program's output. Returns `None` if the helper fails, reading its
/// output fails, or it takes longer than five seconds.
pub fn capture(command: &mut Command) -> Option<String> {
    let limits = Limits::new(Duration::from_secs(5), 500_000_000);
    let mut text = String::new();
    let mut more = true;
    let end = supervise(command.stderr(Stdio::null()), &limits, &|| false, None, read_lines, |line| {
        more = more && append_line(&mut text, &line);
    });
    (matches!(end, Ok(End::Exit(Some(0)))) && !text.trim().is_empty()).then(|| text.trim().to_owned())
}

/// Appends up to the capture limit. Returns whether the next line can be appended.
fn append_line(text: &mut String, line: &str) -> bool {
    const MOST: usize = 64 << 10;
    let left = MOST.saturating_sub(text.len());
    if let Some(part) = line.get(..line.floor_char_boundary(left)) {
        text.push_str(part);
    }
    if line.len() >= left {
        return false;
    }
    text.push('\n');
    text.len() < MOST
}

#[cfg(test)]
#[cfg(unix)]
mod tests {
    use std::io::{self, Read as _};

    use super::{Command, Duration, End, Instant, Limits, Machine, Pipes, append_line, capture, over, read_lines, run, size, sync_channel, watch};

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
    fn a_helper_reads_to_the_end_of_its_input() {
        let text = capture(Command::new("sh").args(["-c", "cat; echo done"]));
        assert_eq!(text.as_deref(), Some("done"));
    }

    #[test]
    fn a_read_error_is_reported_after_a_line() {
        struct Fails;

        impl io::Read for Fails {
            fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
                Err(io::ErrorKind::InvalidData.into())
            }
        }

        let (lines, given) = sync_channel(1);
        assert_eq!(read_lines(b"one\n".as_slice().chain(Fails), &lines).unwrap_err().kind(), io::ErrorKind::InvalidData);
        assert_eq!(given.try_recv().unwrap(), "one");
    }

    #[test]
    fn capture_cuts_a_line_at_a_character_boundary_within_its_limit() {
        let most = 64 << 10;
        let mut text = "a".repeat(most - 4);
        assert!(append_line(&mut text, "b"));
        assert!(!append_line(&mut text, "cé"));
        assert_eq!(text.len(), most - 1);
        assert!(text.ends_with("b\nc"));
    }

    #[test]
    fn a_successful_child_reports_an_input_error() {
        for (script, code) in [("exit 0", 0), ("exit 3", 3)] {
            let mut child = Command::new("sh").args(["-c", script]).spawn().unwrap();
            child.wait().unwrap();
            let (sender, given) = sync_channel::<()>(1);
            drop(sender);
            let (failed, input_errors) = sync_channel(1);
            failed.send(io::ErrorKind::InvalidData.into()).unwrap();
            let pipes = Pipes { given, input_errors };
            let end = watch(&mut child, &pipes, &limits(), &|| false, None, Instant::now(), &mut |_| {});
            if code == 0 {
                assert_eq!(end.unwrap_err().kind(), io::ErrorKind::InvalidData);
            } else {
                assert_eq!(end.unwrap(), End::Exit(Some(code)));
            }
        }
    }

    #[test]
    fn little_free_memory_is_detected_without_a_starting_reading() {
        use std::sync::atomic::{AtomicBool, Ordering};

        static READ: AtomicBool = AtomicBool::new(false);
        let limits = Limits { machine: || READ.swap(true, Ordering::Relaxed).then_some(Machine { total: 800, free: 50 }), ..limits() };
        let before = (limits.machine)();
        assert_eq!(before, None);
        assert_eq!(over(std::process::id(), &limits, before), Some(End::LittleFree(50)));
    }

    #[test]
    fn a_child_that_has_ended_keeps_its_exit_code_after_the_time_limits() {
        let start = Instant::now() - Duration::from_secs(1);
        let mut child = Command::new("sh").args(["-c", "exit 3"]).spawn().unwrap();
        child.wait().unwrap();
        let (sender, given) = sync_channel::<()>(1);
        drop(sender);
        let (_, input_errors) = sync_channel(1);
        let pipes = Pipes { given, input_errors };
        for limits in [Limits { time: Duration::ZERO, ..limits() }, Limits { quiet: Duration::ZERO, ..limits() }] {
            assert_eq!(watch(&mut child, &pipes, &limits, &|| false, None, start, &mut |_| {}).unwrap(), End::Exit(Some(3)));
        }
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
