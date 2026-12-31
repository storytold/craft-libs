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
/// The time to wait in all for the child's last lines after it has ended. The time that the caller takes for
/// them does not count.
const LAST_LINES: Duration = Duration::from_secs(2);
/// Lines or records that wait to be read. A child that writes faster has to wait. Records take at most
/// 4 MiB here.
const WAITING: usize = 64;
/// The most lines or records that are taken after the child has ended. A pipe of the usual 64 KiB holds fewer, so
/// more than this come from another process, which can write without an end.
const LEFT: usize = 128 << 10;
/// The most bytes of output in one piece. A longer line comes in pieces.
const LONGEST: usize = 4096;
/// The most bytes of a helper's output that [`capture`] gives.
const MOST: usize = 64 << 10;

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
/// A line of more than 4096 bytes comes in pieces, which are cut between characters.
/// The worker's input stays open and empty while it runs, so use [`capture`] for an ordinary program that reads
/// its input to the end. The limits are those of [`work`].
/// An error means that the child could not be started or watched, or that it exited successfully and its output
/// could not be read to the end. The child is no longer running when this returns an error.
pub fn run(command: &mut Command, limits: &Limits, mut line: impl FnMut(&str)) -> io::Result<End> {
    supervise(command, limits, &|| false, Some(Box::new(|_| Ok(()))), read_lines, |text: String| line(&text))
}

/// Runs `command`, a program that calls [`Worker::enter_with`](crate::Worker::enter_with). It gets
/// `input`, and each record that it gives goes to `record`. Its input does not end after `input`: it stays open
/// while the worker runs, so the worker must know from the input itself where that ends.
///
/// The child is measured ten times a second, and ended when it goes over a limit or when `stop` gives `true`.
/// On Windows a job object holds the process to its memory limit too. Errors are reported as in [`run`].
/// An input error is reported if the child is still running or exited successfully.
///
/// After a successful exit this waits until `input` returns, for what is left of the child's time and for two seconds
/// at least, or until `stop` gives `true`. An `input` that has not returned by then is an error of kind
/// [`io::ErrorKind::TimedOut`]. A worker that ends without reading all of its input is no error: an `input` that fails
/// with [`io::ErrorKind::BrokenPipe`] counts as done, and one that has not started then is not called.
///
/// The worker must not leave behind a process that keeps its standard output open. After a successful exit that
/// is an error of kind [`io::ErrorKind::TimedOut`], since records can be missing. The thread that reads that
/// output ends only when the last process holding it open closes it or exits.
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
    let _job = unless_ended(craft_win32::job::MemoryJob::around(child, limits.process), child)?;
    let (sender, given) = sync_channel(WAITING);
    let (written, input_result) = sync_channel(1);
    let (bad_output, output_errors) = sync_channel(1);
    // The child's input stays open until this function returns, and a worker ends when it closes. The
    // thread waits for `_open` to go away. It has no time limit of its own: the child would end by itself
    // before `watch` sees that its time is up.
    let (_open, returned) = sync_channel::<()>(1);
    let (to, from) = (child.stdin.take(), child.stdout.take());
    // A worker waits for the first byte, so it does nothing before the job object holds it. Other
    // programs can end without reading it. A child that is ended breaks the pipe, which ends the write.
    if let (Some(mut to), Some(input)) = (to, input) {
        std::thread::Builder::new().spawn(move || {
            let result = to.write_all(b"\n").and_then(|()| input(&mut to)).and_then(|()| to.flush());
            let _ = written.send(result.or_else(|e| if e.kind() == io::ErrorKind::BrokenPipe { Ok(()) } else { Err(e) }));
            let _ = returned.recv();
        })?;
    } else {
        let _ = written.send(Ok(()));
    }
    std::thread::Builder::new().spawn(move || {
        // Report a read error before the output channel closes.
        if let Some(from) = from
            && let Err(e) = read(from, &sender)
        {
            let _ = bad_output.send(e);
        }
    })?;
    watch(child, &Pipes { given, output_errors, input_result }, limits, stop, before, start, &mut take)
}

struct Pipes<T> {
    given: Receiver<T>,
    /// Why the output could not be read to its end. It comes before `given` closes.
    output_errors: Receiver<io::Error>,
    /// How the write of the child's input went, once it has ended. It closes without a result when the caller's code
    /// panics.
    input_result: Receiver<io::Result<()>>,
}

/// A child that is ended when this goes away, also when the caller's code panics.
struct Running(Child);

impl Drop for Running {
    /// A child that the system cannot end is left behind after a second. One that has ended stays as it is.
    fn drop(&mut self) {
        let _ = self.0.kill();
        ends_within(&mut self.0, Duration::from_secs(1));
    }
}

/// Waits for `time` at most. Whether the child has ended.
fn ends_within(child: &mut Child, time: Duration) -> bool {
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(None) if start.elapsed() < time => std::thread::sleep(LOOK),
            status => return matches!(status, Ok(Some(_))),
        }
    }
}

/// What holds the child to its limit. `None` when that failed because the child has already ended: it has an exit
/// status then, and nothing is left to hold.
#[cfg(any(windows, test))]
fn unless_ended<T>(held: io::Result<T>, child: &mut Child) -> io::Result<Option<T>> {
    match held {
        Ok(held) => Ok(Some(held)),
        // a child that is just ending has no status yet, and gets one within the time between two looks
        Err(_) if ends_within(child, LOOK) => Ok(None),
        Err(e) => Err(e),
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
    let mut input: Option<io::Result<()>> = None;
    loop {
        if stop() {
            return Ok(End::Stopped);
        }
        input = input.or_else(|| pipes.input_result.try_recv().ok());
        let time_up = start.elapsed() > limits.time;
        let quiet = heard.elapsed() > limits.quiet;
        // a child that prints without a pause is looked at as often as a silent one
        let look = looked.is_none_or(|at| at.elapsed() >= LOOK);
        if (look || time_up || quiet || matches!(input, Some(Err(_))))
            && let Some(status) = child.try_wait()?
        {
            return ended(status, input, pipes, limits, stop, start, take);
        }
        if let Some(Err(e)) = input {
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

/// How a child ended that has the exit status `status`, after its last output was taken. A success also needs the end of
/// the write of its input, whose result is `input` when it is known.
fn ended<T>(
    status: ExitStatus,
    mut input: Option<io::Result<()>>,
    pipes: &Pipes<T>,
    limits: &Limits,
    stop: &dyn Fn() -> bool,
    start: Instant,
    take: &mut impl FnMut(T),
) -> io::Result<End> {
    let rest = last(&pipes.given, take, stop, LAST_LINES, Instant::now);
    if rest == Rest::Stopped {
        return Ok(End::Stopped);
    }
    let end = match (status.code(), signal(status)) {
        (Some(TOO_BIG), _) => End::TooBig(limits.process),
        (None, Some(signal)) => End::Signal(signal),
        (code, _) => End::Exit(code),
    };
    if end != End::Exit(Some(0)) {
        return Ok(end);
    }
    input = input.or_else(|| pipes.input_result.try_recv().ok());
    // an output that failed does not wait for the input, but an input error that is there already comes first
    let output_error = match rest {
        Rest::Open => Some(io::Error::new(io::ErrorKind::TimedOut, "The output did not end with the process.")),
        Rest::All | Rest::Stopped => pipes.output_errors.try_recv().ok(),
    };
    if let Some(e) = output_error {
        return Err(input.and_then(Result::err).unwrap_or(e));
    }
    let patience = limits.time.saturating_sub(start.elapsed()).max(LAST_LINES);
    let waits = Instant::now();
    loop {
        if let Some(result) = input {
            return result.map(|()| end);
        }
        if stop() {
            return Ok(End::Stopped);
        }
        input = match pipes.input_result.recv_timeout(LOOK) {
            Ok(result) => Some(result),
            Err(RecvTimeoutError::Timeout) if waits.elapsed() < patience => None,
            Err(RecvTimeoutError::Timeout) => {
                Some(Err(io::Error::new(io::ErrorKind::TimedOut, "The write of the input did not end with the process.")))
            }
            Err(RecvTimeoutError::Disconnected) => Some(Err(io::Error::other("The write of the input ended without a result."))),
        };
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

/// How the output of a child that has ended was taken.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Rest {
    /// To its end.
    All,
    /// Not to its end, because it stays open.
    Open,
    /// Not to its end, because the caller asked to stop.
    Stopped,
}

/// Takes what the child gave before it ended. It gives up when it has waited for `patience`, not counting the time in
/// `take`, when `stop` gives `true`, and after [`LEFT`] items. `now` gives the time.
fn last<T>(given: &Receiver<T>, take: &mut impl FnMut(T), stop: &dyn Fn() -> bool, patience: Duration, now: impl Fn() -> Instant) -> Rest {
    let mut waited = Duration::ZERO;
    for _ in 0..LEFT {
        if waited >= patience {
            break;
        }
        if stop() {
            return Rest::Stopped;
        }
        let asked = now();
        let item = given.recv_timeout(LOOK);
        waited = waited.saturating_add(now().saturating_duration_since(asked));
        match item {
            Ok(item) => take(item),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return Rest::All,
        }
    }
    Rest::Open
}

fn read_lines(output: impl Read, lines: &SyncSender<String>) -> io::Result<()> {
    let mut output = BufReader::new(output);
    let mut bytes = Vec::new();
    // ends with the child, whose output it reads
    loop {
        let room = LONGEST.saturating_sub(bytes.len());
        output.by_ref().take(room as u64).read_until(b'\n', &mut bytes)?;
        if bytes.is_empty() {
            return Ok(());
        }
        let text = if bytes.len() == LONGEST && !bytes.ends_with(b"\n") {
            // the line goes on, and its next piece starts with the character or line end that is cut off here
            let cut_off = if bytes.ends_with(b"\r") { 1 } else { bytes.utf8_chunks().last().map_or(0, |chunk| chunk.invalid().len()) };
            let next = bytes.split_off(LONGEST.saturating_sub(cut_off));
            let text = String::from_utf8_lossy(&bytes).into_owned();
            bytes = next;
            text
        } else {
            let text = String::from_utf8_lossy(&bytes).trim_end().to_owned();
            bytes.clear();
            text
        };
        if lines.send(text).is_err() {
            return Ok(());
        }
    }
}

/// Reads the output as it is, in pieces that need not end with a line or a character.
fn read_pieces(mut output: impl Read, pieces: &SyncSender<Vec<u8>>) -> io::Result<()> {
    // ends with the child, whose output it reads
    loop {
        let mut piece = Vec::new();
        if output.by_ref().take(LONGEST as u64).read_to_end(&mut piece)? == 0 || pieces.send(piece).is_err() {
            return Ok(());
        }
    }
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

/// Returns up to 64 KiB of a short helper program's output, without the spaces at the end of each line. Returns
/// `None` if the helper fails, its output cannot be read to the end, or it takes longer than five seconds. Its
/// output ends when no process holds it open, so a helper that leaves such a process behind gives `None` too.
pub fn capture(command: &mut Command) -> Option<String> {
    let limits = Limits::new(Duration::from_secs(5), 500_000_000);
    let mut bytes = Vec::new();
    let end = supervise(command.stderr(Stdio::null()), &limits, &|| false, None, read_pieces, |piece: Vec<u8>| {
        // with the rest of a character that starts before the limit
        let left = (MOST + 3).saturating_sub(bytes.len());
        bytes.extend(piece.into_iter().take(left));
    });
    if !matches!(end, Ok(End::Exit(Some(0)))) {
        return None;
    }
    let text = captured(&bytes);
    (!text.is_empty()).then_some(text)
}

/// The text of at most [`MOST`] bytes that a helper's output starts with.
fn captured(bytes: &[u8]) -> String {
    let text = String::from_utf8_lossy(bytes);
    let text = text.get(..text.floor_char_boundary(MOST)).unwrap_or_default();
    let lines: Vec<&str> = text.lines().map(str::trim_end).collect();
    lines.join("\n").trim().to_owned()
}

#[cfg(test)]
#[cfg(unix)]
mod tests {
    use std::io::{self, Read as _};

    use std::cell::Cell;

    use super::{
        Command, Duration, End, Instant, LAST_LINES, LONGEST, Limits, MOST, Machine, Pipes, Receiver, Rest, capture, captured, last, over,
        read_lines, run, size, sync_channel, unless_ended, watch,
    };

    fn limits() -> Limits {
        Limits { machine: || None, ..Limits::new(Duration::from_secs(30), u64::MAX) }
    }

    /// The pipes of a child whose output can be read.
    fn pipes(given: Receiver<()>, input_result: Receiver<io::Result<()>>) -> Pipes<()> {
        let (_, output_errors) = sync_channel(1);
        Pipes { given, output_errors, input_result }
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
        let start = "a".repeat(MOST - 4);
        let output = format!("{start}b\ncé and more");
        assert_eq!(captured(output.as_bytes()), format!("{start}b\nc"));
        // the output that is kept can end inside a character past the limit
        let output = format!("{}😀", "a".repeat(MOST));
        assert_eq!(captured(&output.as_bytes()[..MOST + 3]), "a".repeat(MOST));
    }

    #[test]
    fn capture_keeps_a_long_line_whole() {
        let line = format!("{}éz", "a".repeat(LONGEST - 1));
        let text = capture(Command::new("sh").args(["-c", "printf '%s \\r\\n%s' \"$0\" \"$0\"", &line]));
        assert_eq!(text, Some(format!("{line}\n{line}")));
    }

    #[test]
    fn a_long_line_comes_in_pieces_of_whole_characters() {
        let start = "a".repeat(LONGEST - 2);
        let pieces = |output: String| {
            let (lines, given) = sync_channel(4);
            read_lines(output.as_bytes(), &lines).unwrap();
            drop(lines);
            given.iter().collect::<Vec<_>>()
        };
        assert_eq!(pieces(format!("{start} éz \nlast ")), [format!("{start} "), "éz".to_owned(), "last".to_owned()]);
        // the two bytes of a line end can be in two pieces
        assert_eq!(pieces(format!("{start}a\r\n")), [format!("{start}a"), String::new()]);
    }

    #[test]
    fn what_a_child_gave_is_taken_at_the_speed_of_the_caller() {
        // the clock moves only while the caller has an item
        let (start, spent) = (Instant::now(), Cell::new(Duration::ZERO));
        let (sender, given) = sync_channel(4);
        for n in 0..4 {
            sender.send(n).unwrap();
        }
        drop(sender);
        let mut taken = Vec::new();
        let mut slow = |n| {
            taken.push(n);
            spent.set(spent.get() + LAST_LINES);
        };
        assert_eq!(last(&given, &mut slow, &|| false, LAST_LINES, || start + spent.get()), Rest::All);
        assert_eq!(taken, [0, 1, 2, 3]);
    }

    #[test]
    fn an_output_that_another_process_writes_to_without_an_end_is_given_up() {
        let (sender, given) = sync_channel(1);
        sender.send(()).unwrap();
        // each item that is taken makes place for the next one
        let mut again = |()| sender.send(()).unwrap();
        let start = Instant::now();
        assert_eq!(last(&given, &mut again, &|| false, LAST_LINES, || start), Rest::Open);
    }

    #[test]
    fn a_successful_child_whose_output_stays_open_is_an_error() {
        for (script, code) in [("exit 0", 0), ("exit 3", 3)] {
            let mut child = Command::new("sh").args(["-c", script]).spawn().unwrap();
            child.wait().unwrap();
            let (_sender, given) = sync_channel::<()>(1);
            let (_written, input_result) = sync_channel(1);
            let pipes = pipes(given, input_result);
            let end = watch(&mut child, &pipes, &limits(), &|| false, None, Instant::now(), &mut |()| {});
            if code == 0 {
                assert_eq!(end.unwrap_err().kind(), io::ErrorKind::TimedOut);
            } else {
                assert_eq!(end.unwrap(), End::Exit(Some(code)));
            }
            // the caller can stop the wait for the output, also with a request that is there only once
            let asked = Cell::new(0);
            let stop = || asked.replace(asked.get() + 1) == 1;
            let end = watch(&mut child, &pipes, &limits(), &stop, None, Instant::now(), &mut |()| {});
            assert_eq!(end.unwrap(), End::Stopped);
        }
    }

    #[test]
    fn a_limit_that_cannot_be_set_is_an_error_only_for_a_running_child() {
        let refused = || Err::<(), _>(io::ErrorKind::PermissionDenied.into());
        let mut ended = Command::new("sh").args(["-c", "exit 0"]).spawn().unwrap();
        assert_eq!(unless_ended(refused(), &mut ended).unwrap(), None);
        assert_eq!(ended.try_wait().unwrap().and_then(|status| status.code()), Some(0));
        let mut waits = Command::new("sleep").arg("60").spawn().unwrap();
        let error = unless_ended(refused(), &mut waits).unwrap_err();
        assert_eq!(unless_ended(Ok(7), &mut waits).unwrap(), Some(7));
        waits.kill().unwrap();
        waits.wait().unwrap();
        assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
    }

    #[test]
    fn a_successful_child_reports_an_input_error() {
        for (script, code) in [("exit 0", 0), ("exit 3", 3)] {
            let mut child = Command::new("sh").args(["-c", script]).spawn().unwrap();
            child.wait().unwrap();
            let (sender, given) = sync_channel::<()>(1);
            drop(sender);
            let (written, input_result) = sync_channel(1);
            written.send(Err(io::ErrorKind::InvalidData.into())).unwrap();
            let pipes = pipes(given, input_result);
            let end = watch(&mut child, &pipes, &limits(), &|| false, None, Instant::now(), &mut |_| {});
            if code == 0 {
                assert_eq!(end.unwrap_err().kind(), io::ErrorKind::InvalidData);
            } else {
                assert_eq!(end.unwrap(), End::Exit(Some(code)));
            }
        }
    }

    #[test]
    fn a_successful_child_waits_for_the_end_of_its_input() {
        let end = |result: Option<io::Result<()>>, stops: bool| {
            let mut child = Command::new("sh").args(["-c", "exit 0"]).spawn().unwrap();
            child.wait().unwrap();
            let (sender, given) = sync_channel::<()>(1);
            drop(sender);
            let (written, input_result) = sync_channel(1);
            // the thread that writes the input keeps its sender after a result
            let kept = result.is_some().then(|| written.clone());
            // the third look at `stop` comes after those for the child and its output, so the input is what is waited for
            let (looks, writer) = (Cell::new(0), Cell::new(Some((written, result))));
            let stop = || {
                looks.set(looks.get() + 1);
                if looks.get() == 3
                    && let Some((written, Some(result))) = writer.take()
                {
                    written.send(result).unwrap();
                }
                stops && looks.get() == 3
            };
            let end = watch(&mut child, &pipes(given, input_result), &limits(), &stop, None, Instant::now(), &mut |()| {});
            assert_eq!(looks.get(), 3, "it waits for nothing more");
            drop(kept);
            end
        };
        assert_eq!(end(Some(Ok(())), false).unwrap(), End::Exit(Some(0)));
        assert_eq!(end(Some(Err(io::ErrorKind::InvalidData.into())), false).unwrap_err().kind(), io::ErrorKind::InvalidData);
        assert_eq!(end(None, false).unwrap_err().kind(), io::ErrorKind::Other, "the code that writes it panicked");
        assert_eq!(end(None, true).unwrap(), End::Stopped);
    }

    #[test]
    fn an_output_error_does_not_wait_for_the_input() {
        let mut child = Command::new("sh").args(["-c", "exit 0"]).spawn().unwrap();
        child.wait().unwrap();
        let (sender, given) = sync_channel::<()>(1);
        drop(sender);
        let (bad_output, output_errors) = sync_channel(1);
        bad_output.send(io::ErrorKind::InvalidData.into()).unwrap();
        let (_written, input_result) = sync_channel(1);
        let looks = Cell::new(0);
        // the third look at `stop` would be in the wait for the input
        let stop = || {
            looks.set(looks.get() + 1);
            looks.get() == 3
        };
        let pipes = Pipes { given, output_errors, input_result };
        let end = watch(&mut child, &pipes, &limits(), &stop, None, Instant::now(), &mut |()| {});
        assert_eq!(end.unwrap_err().kind(), io::ErrorKind::InvalidData);
        assert_eq!(looks.get(), 2);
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
        let (_, input_result) = sync_channel(1);
        let pipes = pipes(given, input_result);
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
