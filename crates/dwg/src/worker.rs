//! The DWG reader and writer in a child process.
//!
//! An allocation failure or stack overflow in the third-party code ends the process it runs in, and
//! `catch_unwind` can't stop that. So the app runs them in a copy of itself: [`use_own_worker`] says
//! how to start one, and [`serve_if_asked`], first thing in `main`, turns the copy into a worker
//! that reads one request from standard input and writes one reply to standard output. A file that
//! kills the worker then costs that one open or save, and every other open drawing stays safe.
//!
//! Without a worker [`decode`], [`encode_as`], [`encode_noted`] and [`encode_kept_noted`] refuse
//! rather than run the conversion in the calling process, because the third-party code is the part
//! that can end a process.
//! [`allow_in_process`] is the explicit exception, for input the caller knows is trusted (tests, or
//! bytes this process produced itself). There's no memory limit on the worker yet: that takes
//! per-platform system calls, which `unsafe_code = "forbid"` keeps out of this crate.
//!
//! A reply comes from a process that just handled a possibly hostile file, so it is parsed as
//! untrusted input.

use std::ffi::OsString;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::time::{Duration, Instant};

use super::Limits;
use super::progress::{DecodeError, DecodeProgress, DecodeStage};

/// The argument that makes the app a worker.
pub const WORKER_ARG: &str = "--dwg-worker";
/// Bumped when the messages change: an app updated while running may start a newer copy.
const PROTOCOL: u8 = 2;
const DECODE: u8 = 1;
const ENCODE: u8 = 2;
const CRASH: u8 = 0xff;
/// Only with `test-hooks`: the worker reports a little progress, then waits for ever.
#[cfg(feature = "test-hooks")]
const STALL: u8 = 0xfe;
/// How often a cancellable call looks at its cancel check and at what the worker has reported.
const SLICE: Duration = Duration::from_millis(25);
/// How long one file may take before the worker is stopped. It can't be interrupted otherwise.
const TIMEOUT: Duration = Duration::from_secs(30 * 60);
/// Most bytes accepted for what a reply carries besides the drawing.
const MAX_NOTES_BYTES: u64 = 64 << 20;
/// Most bytes accepted as a written DWG.
const MAX_DWG_REPLY: u64 = 2 << 30;
/// Most bytes one request holds: the largest input, whichever the direction, and its header.
const MAX_REQUEST: u64 = (2 << 30) + 256;
/// What a conversion says when it has no worker and is not allowed to run here.
const NO_WORKER: &str = "DWG: no worker is configured, so this file was not converted; \
     call use_worker or use_own_worker at startup, or allow_in_process for input that is trusted";

struct Worker {
    program: PathBuf,
    args: Vec<OsString>,
}

static WORKER: Mutex<Option<Worker>> = Mutex::new(None);
/// Whether this process may run the conversion itself, set only by [`allow_in_process`].
static IN_PROCESS: AtomicBool = AtomicBool::new(false);

/// Start `program args` as the worker from now on. `program` must call [`serve_if_asked`].
pub fn use_worker(program: PathBuf, args: Vec<OsString>) {
    if let Ok(mut w) = WORKER.lock() {
        *w = Some(Worker { program, args });
    }
}

/// Use a copy of this program as the worker, started with [`WORKER_ARG`]. If its path can't be
/// found, the worker setting does not change. When no worker was set before, [`decode`],
/// [`encode_as`], [`encode_noted`] and [`encode_kept_noted`] then refuse unless
/// [`allow_in_process`] was called.
pub fn use_own_worker() {
    match std::env::current_exe() {
        Ok(program) => use_worker(program, vec![WORKER_ARG.into()]),
        Err(e) => log::warn!("DWG worker: can't find this program: {e}"),
    }
}

/// Let [`decode`], [`encode_as`], [`encode_noted`] and [`encode_kept_noted`] run the conversion in
/// this process when no worker is set.
///
/// This opts out of the isolation the crate exists for: the third-party code allocates from sizes
/// a hostile file declares, and a failed allocation ends the process. Call it for input the caller
/// knows is trusted (tests, or bytes this process produced), never for a file that arrived from
/// outside.
pub fn allow_in_process() {
    IN_PROCESS.store(true, Ordering::Relaxed);
}

fn in_process_allowed() -> bool {
    IN_PROCESS.load(Ordering::Relaxed)
}

/// Serve one request and return the exit code if this process was started as a worker.
pub fn serve_if_asked() -> Option<i32> {
    (std::env::args_os().nth(1)? == WORKER_ARG).then(|| serve(std::io::stdin().lock(), std::io::stdout().lock()))
}

/// [`super::dwg_to_dxf_noted`] in the worker. With no worker configured this is refused unless
/// [`allow_in_process`] was called; a configured worker that cannot start is an error.
pub fn decode(bytes: &[u8], limits: Limits) -> Result<(Vec<u8>, Vec<String>), String> {
    // Before starting a process, and so the same limit holds with or without one.
    if bytes.len() > limits.max_dwg_bytes {
        return super::dwg_to_dxf_noted(bytes, limits);
    }
    let reply_limit = (limits.max_dxf_bytes as u64).saturating_add(MAX_NOTES_BYTES);
    match call(&request(DECODE, limits, ""), bytes, reply_limit, "reading this file") {
        Some(reply) => reply?,
        None if in_process_allowed() => super::dwg_to_dxf_noted(bytes, limits),
        None => Err(NO_WORKER.to_string()),
    }
}

/// [`super::dxf_to_dwg_as`] in the worker. Refused without a worker unless [`allow_in_process`]
/// was called.
pub fn encode_as(dxf: &[u8], version: &str) -> Result<Vec<u8>, String> {
    encode_noted(dxf, version).map(|(dwg, _)| dwg)
}

/// [`super::dxf_to_dwg_noted`] in the worker. What the writer left out comes back as notes of
/// `TYPE<tab>count`.
pub fn encode_noted(dxf: &[u8], version: &str) -> Result<(Vec<u8>, super::Unwritten), String> {
    encode_kept_noted(dxf, version, None)
}

/// [`encode_noted`] for a DXF whose carried-over groups were read from a file of version `kept`
/// ([`super::dxf_to_dwg_kept_noted`]); `None` is [`encode_noted`].
pub fn encode_kept_noted(dxf: &[u8], version: &str, kept: Option<&str>) -> Result<(Vec<u8>, super::Unwritten), String> {
    if u8::try_from(version.len()).is_err() {
        return Err(super::unsupported(version));
    }
    // A kept version too long to send is unsupported by this bridge and changes nothing.
    let kept = kept.filter(|k| u8::try_from(k.len()).is_ok());
    let mut header = request(ENCODE, Limits::DEFAULT, version);
    push_str(&mut header, kept.unwrap_or(""));
    match call(&header, dxf, MAX_DWG_REPLY, "writing this file") {
        Some(reply) => reply?.map(|(dwg, notes)| (dwg, unwritten_from(&notes))),
        None if in_process_allowed() => encode_here(dxf, version, kept),
        None => Err(NO_WORKER.to_string()),
    }
}

/// The conversion in this process.
fn encode_here(dxf: &[u8], version: &str, kept: Option<&str>) -> Result<(Vec<u8>, super::Unwritten), String> {
    match kept {
        Some(kept) => super::dxf_to_dwg_kept_noted(dxf, version, kept),
        None => super::dxf_to_dwg_noted(dxf, version),
    }
}

fn unwritten_from(notes: &[String]) -> super::Unwritten {
    notes.iter().filter_map(|n| n.split_once('\t')).filter_map(|(kind, n)| Some((kind.to_string(), n.parse::<usize>().ok()?))).fold(
        super::Unwritten::new(),
        |mut m, (kind, n)| {
            *m.entry(kind).or_insert(0) = n;
            m
        },
    )
}

/// [`decode`] for a read the user can stop, with progress.
///
/// `cancel` is asked every few milliseconds while the worker runs. When it says stop, the worker
/// process is killed and the call returns [`DecodeError::Cancelled`]; so it does when `cancel` says
/// stop on the call's last look, even though the worker had finished, because nobody wants the
/// drawing then. `progress` first gets [`DecodeStage::Starting`], as soon as the worker is running,
/// and then where the worker is, looked at every few milliseconds and, while the DWG's objects are
/// decoded, how far it is. It only ever moves forward, and it ends in [`DecodeStage::Writing`] when
/// the conversion succeeds. A stage the worker passes between two looks is not reported: the report
/// is the latest position, not a log of every step. Both callbacks run on this thread.
///
/// Without a worker, and with [`allow_in_process`] called, the conversion runs in this process
/// and cannot be stopped part-way (the reader has no cancel check): `cancel` is asked before and
/// after, and nothing is reported. A configured worker that cannot start is an error.
///
/// # Errors
///
/// [`DecodeError::Cancelled`], or [`DecodeError::Failed`] with what [`decode`] would return.
pub fn decode_with_cancel(
    bytes: &[u8],
    limits: Limits,
    cancel: &dyn Fn() -> bool,
    progress: &mut dyn FnMut(DecodeProgress),
) -> Result<(Vec<u8>, Vec<String>), DecodeError> {
    if cancel() {
        return Err(DecodeError::Cancelled);
    }
    // Before starting a process, and so the same limit holds with or without one.
    if bytes.len() > limits.max_dwg_bytes {
        return super::dwg_to_dxf_noted(bytes, limits).map_err(DecodeError::Failed);
    }
    let reply_limit = (limits.max_dxf_bytes as u64).saturating_add(MAX_NOTES_BYTES);
    let mut watch = Watch { cancel, progress, last: None };
    match call_watched(&request(DECODE, limits, ""), bytes, reply_limit, "reading this file", Some(&mut watch)) {
        Some(Ok(reply)) => reply.map_err(DecodeError::Failed),
        Some(Err(Stop::Cancelled)) => Err(DecodeError::Cancelled),
        Some(Err(Stop::Message(m))) => Err(DecodeError::Failed(m)),
        None if in_process_allowed() => {
            let done = super::dwg_to_dxf_noted(bytes, limits).map_err(DecodeError::Failed);
            if cancel() { Err(DecodeError::Cancelled) } else { done }
        }
        None => Err(DecodeError::Failed(NO_WORKER.to_string())),
    }
}

/// A request that makes the worker report a little progress and then wait for ever, so a test can
/// show that a cancel stops it. Only with the `test-hooks` feature: without it the worker has no such
/// request.
///
/// # Errors
///
/// [`DecodeError::Cancelled`] when `cancel` says stop; anything else is a failure of the test.
#[cfg(feature = "test-hooks")]
#[doc(hidden)]
pub fn stall_worker_for_test(cancel: &dyn Fn() -> bool, progress: &mut dyn FnMut(DecodeProgress)) -> Result<(), DecodeError> {
    let mut watch = Watch { cancel, progress, last: None };
    match call_watched(&request(STALL, Limits::DEFAULT, ""), &[], 1024, "testing", Some(&mut watch)) {
        Some(Err(Stop::Cancelled)) => Err(DecodeError::Cancelled),
        Some(Err(Stop::Message(m)) | Ok(Err(m))) => Err(DecodeError::Failed(m)),
        Some(Ok(Ok(_))) => Ok(()),
        None => Err(DecodeError::Failed("no worker".to_string())),
    }
}

/// The process id of the worker the last call started, for a test that checks it is gone.
#[cfg(feature = "test-hooks")]
#[doc(hidden)]
pub fn last_worker_pid_for_test() -> Option<u32> {
    Some(LAST_PID.load(Ordering::Relaxed)).filter(|&p| p != 0)
}

#[cfg(feature = "test-hooks")]
static LAST_PID: AtomicU32 = AtomicU32::new(0);

/// What a caller watching a call sees and can do: its cancel check, and where it sends progress.
struct Watch<'a> {
    cancel: &'a dyn Fn() -> bool,
    progress: &'a mut dyn FnMut(DecodeProgress),
    /// The last mark sent on, in the form [`mark`] makes; `None` before the first.
    last: Option<u32>,
}

impl Watch<'_> {
    /// Send on what the worker has reported (the packed mark of [`pump_stderr`]) when it is further
    /// on than the last one sent; the first mark is always sent.
    fn poll(&mut self, packed: u32) {
        if self.last.is_none_or(|last| packed > last) {
            self.last = Some(packed);
            (self.progress)(unmark(packed));
        }
    }
}

/// Kills the worker when a panic goes through the call.
struct KillOnUnwind<'a>(&'a mut std::process::Child);

impl Drop for KillOnUnwind<'_> {
    fn drop(&mut self) {
        if std::thread::panicking() {
            let _ = self.0.kill();
            // Reap it too: the unwind skips the normal wait, and a killed child that is
            // never waited for stays a zombie on Unix, which still answers `kill -0`.
            let _ = self.0.wait();
        }
    }
}

/// Why a watched call returned no reply.
enum Stop {
    Cancelled,
    Message(String),
}

/// A stage and thousandths done in one number that only grows: the stage in the high half.
fn mark(stage: DecodeStage, per_mille: u16) -> u32 {
    ((stage as u32) << 16) | u32::from(per_mille)
}

fn unmark(packed: u32) -> DecodeProgress {
    let stage = match packed >> 16 {
        0 => DecodeStage::Starting,
        1 => DecodeStage::Reading,
        2 => DecodeStage::Converting,
        _ => DecodeStage::Writing,
    };
    DecodeProgress { stage, per_mille: (stage == DecodeStage::Reading).then(|| u16::try_from(packed & 0xffff).unwrap_or(1000)) }
}

/// What one line the worker wrote to its standard error says, as a mark: `P <0..=1000>` is how far
/// the reader is, `S read|convert|write` the stage begun. Anything else (a library's own message, an
/// over-long line) says nothing.
fn parse_line(line: &[u8]) -> Option<u32> {
    let text = std::str::from_utf8(line).ok()?.trim_end_matches('\r');
    if let Some(n) = text.strip_prefix("P ") {
        let n: u16 = n.parse().ok().filter(|&n| n <= 1000)?;
        return Some(mark(DecodeStage::Reading, n));
    }
    match text.strip_prefix("S ")? {
        "read" => Some(mark(DecodeStage::Reading, 0)),
        "convert" => Some(mark(DecodeStage::Converting, 0)),
        "write" => Some(mark(DecodeStage::Writing, 0)),
        _ => None,
    }
}

/// Read what a worker writes to its standard error until it closes it, keeping the furthest mark
/// in `furthest`. Always reads to the end, so the worker is never held up by a full pipe; keeps at
/// most one short line.
fn pump_stderr(mut from: impl Read, furthest: &AtomicU32) {
    const LONGEST: usize = 32;
    let (mut buf, mut line, mut too_long) = ([0u8; 4096], Vec::with_capacity(LONGEST), false);
    loop {
        let n = match from.read(&mut buf) {
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Ok(0) | Err(_) => break,
            Ok(n) => n,
        };
        for &b in &buf[..n] {
            if b == b'\n' {
                if let Some(m) = (!too_long).then(|| parse_line(&line)).flatten() {
                    furthest.fetch_max(m, Ordering::Relaxed);
                }
                line.clear();
                too_long = false;
            } else if line.len() < LONGEST {
                line.push(b);
            } else {
                too_long = true;
            }
        }
    }
}

/// Make the worker abort, as the third-party code can: what the tests prove isolation with.
#[doc(hidden)]
pub fn crash_worker_for_test() -> Result<(), String> {
    call(&request(CRASH, Limits::DEFAULT, ""), &[], 1024, "testing").ok_or("no worker")??.map(|_| ())
}

fn request(op: u8, limits: Limits, version: &str) -> Vec<u8> {
    let mut r = vec![PROTOCOL, op];
    r.extend((limits.max_dwg_bytes as u64).to_le_bytes());
    r.extend((limits.max_dxf_bytes as u64).to_le_bytes());
    push_str(&mut r, version);
    r
}

/// `text` with a one-byte length before it; callers keep it under 256 bytes.
fn push_str(r: &mut Vec<u8>, text: &str) {
    r.push(u8::try_from(text.len()).unwrap_or(0));
    r.extend(text.as_bytes());
}

type Reply = Result<(Vec<u8>, Vec<String>), String>;

/// Run one request in a worker. `None`: no worker is configured, so the caller decides what to do
/// (convert here only with [`allow_in_process`], or refuse). `Err`: a configured worker could not
/// start or went wrong, and `doing` says at what, for the user.
fn call(header: &[u8], payload: &[u8], reply_limit: u64, doing: &str) -> Option<Result<Reply, String>> {
    Some(match call_watched(header, payload, reply_limit, doing, None)? {
        Ok(reply) => Ok(reply),
        Err(Stop::Message(m)) => Err(m),
        // Nothing watches this call, so nothing can stop it.
        Err(Stop::Cancelled) => Err(format!("{doing} was cancelled")),
    })
}

/// [`call`] that a `watch` can stop and that tells it what the worker reports. The worker's
/// standard error is read for the whole call either way, so a worker that writes there is never held up.
fn call_watched(header: &[u8], payload: &[u8], reply_limit: u64, doing: &str, mut watch: Option<&mut Watch<'_>>) -> Option<Result<Reply, Stop>> {
    let mut command = {
        let worker = WORKER.lock().ok()?;
        let worker = worker.as_ref()?;
        let mut c = Command::new(&worker.program);
        c.args(&worker.args);
        c
    };
    command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = match command.spawn() {
        Ok(c) => c,
        Err(e) => {
            // A worker is configured but cannot run: never fall back to decoding here.
            log::warn!("DWG worker: can't start it: {e}");
            return Some(Err(Stop::Message(format!("the DWG worker could not start ({e}); nothing else is affected"))));
        }
    };
    #[cfg(feature = "test-hooks")]
    LAST_PID.store(child.id(), Ordering::Relaxed);
    let (Some(mut to_child), Some(from_child), Some(from_child_err)) = (child.stdin.take(), child.stdout.take(), child.stderr.take()) else {
        let _ = child.kill();
        let _ = child.wait();
        return Some(Err(Stop::Message("the DWG worker could not start (no pipes); nothing else is affected".to_string())));
    };
    // Shared with a thread that is not joined: see below.
    let furthest = std::sync::Arc::new(AtomicU32::new(0));
    let mut cancelled = false;
    let received = std::thread::scope(|scope| {
        // First, before any thread is started: a panic (a callback, or a thread that could not be
        // started) must not leave the worker running, because the scope waits for the threads
        // below, and they wait for the worker's pipes to close, before the panic goes on.
        let guard = KillOnUnwind(&mut child);
        if let Some(w) = watch.as_deref_mut() {
            w.poll(mark(DecodeStage::Starting, 0));
        }
        // Written beside the read: a worker that replies before it has read everything, or dies,
        // must block neither side. A failed write shows up as the reply going wrong.
        scope.spawn(move || {
            let _ = to_child.write_all(header).and_then(|()| to_child.write_all(payload));
        });
        let (tx, rx) = channel();
        scope.spawn(move || {
            let mut reply = Vec::new();
            let read = from_child.take(reply_limit).read_to_end(&mut reply);
            let _ = tx.send(read.map(|_| reply));
        });
        // Not in the scope: a helper process that inherited the worker's standard error and keeps it
        // open must not hold the call up after the reply or a cancel. The thread ends when the pipe
        // closes; the call only ever reads the mark. If it cannot start, nothing is reported.
        let pump = std::sync::Arc::clone(&furthest);
        let _ = std::thread::Builder::new().name("dwg-worker-stderr".into()).spawn(move || pump_stderr(from_child_err, &pump));
        // A call nobody watches waits the whole time at once; a watched one in short slices, so it
        // sees a cancel soon and passes on what the worker has reported.
        let deadline = Instant::now() + TIMEOUT;
        let slice = if watch.is_some() { SLICE } else { TIMEOUT };
        let received = loop {
            match rx.recv_timeout(slice) {
                Err(RecvTimeoutError::Timeout) => {
                    if let Some(w) = watch.as_deref_mut() {
                        w.poll(furthest.load(Ordering::Relaxed));
                        if (w.cancel)() {
                            cancelled = true;
                            break Err(RecvTimeoutError::Timeout);
                        }
                    }
                    if Instant::now() >= deadline {
                        break Err(RecvTimeoutError::Timeout);
                    }
                }
                other => break other,
            }
        };
        // Stopping it ends its pipes, so the threads above finish and the scope can end.
        if matches!(received, Err(RecvTimeoutError::Timeout)) {
            let _ = guard.0.kill();
        }
        received
    });
    let status = child.wait();
    let stopped = || format!("the DWG worker stopped while {doing}; nothing else is affected");
    let reply = match (received, status) {
        (Err(RecvTimeoutError::Timeout), _) if cancelled => return Some(Err(Stop::Cancelled)),
        (Err(RecvTimeoutError::Timeout), _) => Err(format!("{doing} took too long, so the DWG worker was stopped; nothing else is affected")),
        (Ok(Ok(reply)), Ok(status)) if status.success() => parse_reply(reply).ok_or_else(stopped),
        _ => Err(stopped()),
    };
    if let Some(w) = watch {
        // The worker has ended. What the stderr thread has read so far is in the mark; it may still be
        // reading the worker's last lines, so a failed or cancelled call can show an earlier stage than the
        // worker reached. A reply that came with a cancel is not wanted.
        w.poll(furthest.load(Ordering::Relaxed));
        if matches!(reply, Ok(Ok(_))) {
            w.poll(mark(DecodeStage::Writing, 0));
        }
        if (w.cancel)() {
            return Some(Err(Stop::Cancelled));
        }
    }
    Some(reply.map_err(Stop::Message))
}

/// Take `n` bytes off the front of `b`.
fn take<'a>(b: &mut &'a [u8], n: usize) -> Option<&'a [u8]> {
    let (head, tail) = b.split_at_checked(n)?;
    *b = tail;
    Some(head)
}

fn take_u32(b: &mut &[u8]) -> Option<usize> {
    let bytes: [u8; 4] = take(b, 4)?.try_into().ok()?;
    usize::try_from(u32::from_le_bytes(bytes)).ok()
}

fn take_u64(b: &mut &[u8]) -> Option<u64> {
    Some(u64::from_le_bytes(take(b, 8)?.try_into().ok()?))
}

/// A reply: 0, the note count, each note with its length, then the bytes with their length; or 1
/// and a message. `None` when it isn't one, whole. Takes the reply, because the bytes can be most
/// of the memory the app may use: they are kept, not copied.
fn parse_reply(mut reply: Vec<u8>) -> Option<Reply> {
    let total = reply.len();
    let mut b = &reply[..];
    match *take(&mut b, 1)?.first()? {
        0 => {
            let count = take_u32(&mut b)?;
            let mut notes = Vec::new();
            for _ in 0..count {
                let n = take_u32(&mut b)?;
                notes.push(String::from_utf8_lossy(take(&mut b, n)?).into_owned());
            }
            let n = usize::try_from(take_u64(&mut b)?).ok()?;
            if b.len() != n {
                return None;
            }
            reply.drain(..total - n);
            Some(Ok((reply, notes)))
        }
        1 => Some(Err(String::from_utf8_lossy(b).into_owned())),
        _ => None,
    }
}

fn write_reply(out: &mut impl Write, reply: Reply) -> std::io::Result<()> {
    match reply {
        Ok((bytes, notes)) => {
            out.write_all(&[0])?;
            out.write_all(&u32::try_from(notes.len()).unwrap_or(0).to_le_bytes())?;
            for note in &notes {
                out.write_all(&u32::try_from(note.len()).unwrap_or(0).to_le_bytes())?;
                if u32::try_from(note.len()).is_ok() {
                    out.write_all(note.as_bytes())?;
                }
            }
            out.write_all(&(bytes.len() as u64).to_le_bytes())?;
            out.write_all(&bytes)?;
        }
        Err(e) => {
            out.write_all(&[1])?;
            out.write_all(e.as_bytes())?;
        }
    }
    out.flush()
}

/// What a request asks for, or why it can't be served.
fn handle(mut b: &[u8]) -> Reply {
    let bad = || "the DWG worker got a request it can't read (a different bridge version?)".to_string();
    if take(&mut b, 1).and_then(<[u8]>::first) != Some(&PROTOCOL) {
        return Err(bad());
    }
    let op = take(&mut b, 1).and_then(<[u8]>::first).copied().ok_or_else(bad)?;
    let max_dwg_bytes = take_u64(&mut b).and_then(|n| usize::try_from(n).ok()).ok_or_else(bad)?;
    let max_dxf_bytes = take_u64(&mut b).and_then(|n| usize::try_from(n).ok()).ok_or_else(bad)?;
    let version_len = take(&mut b, 1).and_then(<[u8]>::first).copied().ok_or_else(bad)?;
    let version = take(&mut b, usize::from(version_len)).and_then(|v| std::str::from_utf8(v).ok()).ok_or_else(bad)?;
    match op {
        DECODE => super::dwg_to_dxf_noted_with(b, Limits { max_dwg_bytes, max_dxf_bytes }, &stderr_hooks()),
        ENCODE => {
            // The version the DXF's carried-over groups were read from; empty for none.
            let kept_len = take(&mut b, 1).and_then(<[u8]>::first).copied().ok_or_else(bad)?;
            let kept = take(&mut b, usize::from(kept_len)).and_then(|v| std::str::from_utf8(v).ok()).ok_or_else(bad)?;
            encode_here(b, version, (!kept.is_empty()).then_some(kept))
                .map(|(dwg, left_out)| (dwg, left_out.iter().map(|(kind, n)| format!("{kind}\t{n}")).collect()))
        }
        CRASH => std::process::abort(),
        #[cfg(feature = "test-hooks")]
        STALL => stall(),
        _ => Err(bad()),
    }
}

/// What the conversion reports, as lines on standard error for [`pump_stderr`]: `P n` when the
/// reader's progress changes, `S name` at each stage.
fn stderr_hooks() -> super::Hooks {
    let last = std::sync::Arc::new(std::sync::atomic::AtomicU32::new(u32::MAX));
    super::Hooks {
        progress: Some(std::sync::Arc::new(move |n: u16| {
            if last.swap(u32::from(n), Ordering::Relaxed) != u32::from(n) {
                let _ = writeln!(std::io::stderr().lock(), "P {n}");
            }
        })),
        stage: |name| {
            let _ = writeln!(std::io::stderr().lock(), "S {name}");
        },
    }
}

/// The `test-hooks` request that never ends: a stage and some progress, then nothing.
#[cfg(feature = "test-hooks")]
fn stall() -> Reply {
    let _ = write!(std::io::stderr().lock(), "S read\nP 250\n");
    loop {
        std::thread::sleep(Duration::from_secs(3600));
    }
}

/// Serve the one request on `input`. The exit code is 0 unless the reply couldn't be sent.
fn serve(input: impl Read, mut output: impl Write) -> i32 {
    let mut request = Vec::new();
    let reply = match input.take(MAX_REQUEST).read_to_end(&mut request) {
        Ok(_) => handle(&request),
        Err(e) => Err(format!("the DWG worker could not read its request: {e}")),
    };
    i32::from(write_reply(&mut output, reply).is_err())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wire(reply: Reply) -> Vec<u8> {
        let mut out = Vec::new();
        write_reply(&mut out, reply).unwrap();
        out
    }

    #[test]
    fn the_stderr_of_a_worker_says_where_it_is_and_nothing_else_counts() {
        let furthest = AtomicU32::new(0);
        let long = "x".repeat(100);
        let noise = format!("S read\nwarning: something\nP 5000\nP -1\nP 12\r\n{long}P 900\nP 7\nS bogus\n{long}\nS convert\nP 999\nS wri");
        pump_stderr(noise.as_bytes(), &furthest);
        // 900 came after a long line, so it was skipped with it; the cut-off last line is skipped too.
        let seen = unmark(furthest.load(Ordering::Relaxed));
        assert_eq!(seen, DecodeProgress { stage: DecodeStage::Converting, per_mille: None });
        assert_eq!(unmark(mark(DecodeStage::Reading, 250)), DecodeProgress { stage: DecodeStage::Reading, per_mille: Some(250) });
        assert!(mark(DecodeStage::Reading, 1000) < mark(DecodeStage::Converting, 0), "a later stage is always further on");
        assert_eq!(parse_line(b"P 1001"), None);
    }

    #[test]
    fn a_decode_that_is_cancelled_before_it_starts_is_cancelled_whatever_the_worker() {
        let r = decode_with_cancel(b"AC1032", Limits::DEFAULT, &|| true, &mut |_| panic!("nothing is reported"));
        assert_eq!(r.unwrap_err(), DecodeError::Cancelled, "not the refusal for having no worker");
    }

    #[test]
    fn what_the_writer_left_out_survives_the_reply() {
        let notes = vec!["ACME_WIDGET\t2".to_string(), "not a count".to_string(), "X\tmany".to_string()];
        assert_eq!(unwritten_from(&notes), [("ACME_WIDGET".to_string(), 2)].into_iter().collect());
    }

    #[test]
    fn replies_round_trip() {
        let ok: Reply = Ok((b"bytes".to_vec(), vec!["one".into(), "two é".into()]));
        assert_eq!(parse_reply(wire(ok.clone())), Some(ok));
        let failed: Reply = Err("DWG: no".into());
        assert_eq!(parse_reply(wire(failed.clone())), Some(failed));
    }

    #[test]
    fn a_reply_cut_short_or_made_up_is_refused() {
        let whole = wire(Ok((b"bytes".to_vec(), vec!["note".into()])));
        for n in 0..whole.len() {
            assert_eq!(parse_reply(whole[..n].to_vec()), None, "cut at {n}");
        }
        assert_eq!(parse_reply(vec![7, 0, 0]), None);
        // A note count far beyond what follows ends at the first missing note.
        assert_eq!(parse_reply(vec![0, 0xff, 0xff, 0xff, 0xff]), None);
        assert_eq!(parse_reply(vec![0, 1, 0, 0, 0, 0xff, 0xff, 0xff, 0xff]), None);
    }

    #[test]
    fn a_request_it_cannot_read_is_an_error_not_a_crash() {
        for request in [
            &[][..],
            &[PROTOCOL + 1, DECODE],
            &[PROTOCOL],
            &[PROTOCOL, DECODE, 1, 2, 3],
            &[PROTOCOL, 9, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
        ] {
            assert!(handle(request).is_err(), "{request:?}");
        }
    }

    /// An encode request carries the kept version after the target one; a request without it is
    /// one it can't read, and one with it reaches the converter.
    #[test]
    fn an_encode_request_carries_the_kept_version() {
        let bad = "the DWG worker got a request it can't read (a different bridge version?)";
        let short = self::request(ENCODE, Limits::DEFAULT, "AC1032");
        assert_eq!(handle(&short).unwrap_err(), bad);
        for kept in ["", "AC1032"] {
            let mut request = self::request(ENCODE, Limits::DEFAULT, "AC1032");
            push_str(&mut request, kept);
            request.extend(b"not a drawing");
            let err = handle(&request).unwrap_err();
            assert_ne!(err, bad, "kept {kept:?}");
        }
    }

    /// A conversion is refused rather than run here, and a worker that cannot start is an error:
    /// neither case may turn into decoding a (possibly hostile) file in this process.
    #[test]
    fn a_conversion_is_refused_without_a_worker_and_never_falls_back_to_this_process() {
        // No worker is configured and nothing opted in.
        assert_eq!(decode(b"AC1032", Limits::DEFAULT).unwrap_err(), NO_WORKER);
        assert_eq!(encode_as(b"not a dxf", "AC1032").unwrap_err(), NO_WORKER);
        // Trusted input may run here, and the reader still reports a file it cannot read.
        allow_in_process();
        assert!(in_process_allowed());
        assert!(decode(b"AC1032", Limits::DEFAULT).is_err());
        assert!(encode_as(b"not a dxf", "AC1032").is_err());
        // A configured worker that cannot start is an error even after the opt-in: the conversion
        // never runs here instead.
        use_worker(PathBuf::from("/nonexistent/craft-dwg-worker"), Vec::new());
        assert!(decode(b"AC1032", Limits::DEFAULT).unwrap_err().contains("could not start"));
        assert!(encode_as(b"not a dxf", "AC1032").unwrap_err().contains("could not start"));
    }

    #[test]
    fn serving_reports_a_decode_failure_as_a_reply() {
        let mut request = self::request(DECODE, Limits::DEFAULT, "");
        request.extend(b"AC1032 not really a drawing");
        let mut out = Vec::new();
        assert_eq!(serve(&request[..], &mut out), 0);
        assert!(matches!(parse_reply(out.clone()), Some(Err(_))), "{out:?}");
    }
}
