//! The DWG reader and writer in a child process.
//!
//! An allocation failure or stack overflow in the third-party code ends the process it runs in, and
//! `catch_unwind` can't stop that. So the app runs them in a copy of itself: [`use_own_worker`] says
//! how to start one, and [`serve_if_asked`], first thing in `main`, turns the copy into a worker
//! that reads one request from standard input and writes one reply to standard output. A file that
//! kills the worker then costs that one open or save, and every other open drawing stays safe.
//!
//! [`decode_to`] is [`decode`] for a large drawing: the DXF goes to a writer of the caller as it is
//! made, with progress, and the read can be canceled.
//!
//! Without a worker [`decode`], [`decode_to`], [`encode_as`], [`encode_noted`] and [`encode_kept_noted`] refuse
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
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::time::Duration;

use super::{FreeMemory, LimitOptions, Limits};

mod stream;
pub use stream::decode_to;

/// The argument that makes the app a worker.
pub const WORKER_ARG: &str = "--dwg-worker";
/// Bumped when the messages change: an app updated while running may start a newer copy.
const PROTOCOL: u8 = 6;
const DECODE: u8 = 1;
const ENCODE: u8 = 2;
const CRASH: u8 = 0xff;
/// How long one file may take before the worker is stopped. It can't be interrupted otherwise.
const TIMEOUT: Duration = Duration::from_secs(30 * 60);
/// Most bytes accepted for what a reply carries besides the drawing.
const MAX_NOTES_BYTES: u64 = 64 << 20;
/// Most bytes accepted as a written DWG.
const MAX_DWG_REPLY: u64 = 2 << 30;
/// Most bytes one request holds: the largest input, whichever the direction (a DXF to write may
/// take up to [`Limits::MAX_DXF_BYTES`]), and its header (at most 547 bytes with both version
/// strings at their longest).
const MAX_REQUEST: u64 = Limits::MAX_DXF_BYTES + 1024;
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
    // Leave stdout unlocked for progress reports from the DWG reader's threads.
    (std::env::args_os().nth(1)? == WORKER_ARG).then(|| serve(std::io::stdin().lock(), std::io::stdout()))
}

/// [`super::dwg_to_dxf_noted`] in the worker. With no worker configured this is refused unless
/// [`allow_in_process`] was called; a configured worker that cannot start is an error.
pub fn decode(bytes: &[u8], limits: Limits) -> Result<(Vec<u8>, Vec<String>), String> {
    decode_options(bytes, LimitOptions::fixed(limits))
}

/// [`decode`] within `options` ([`super::dwg_to_dxf_noted_options`]): the worker is given what the
/// options know of the memory, so its error says what the app knew, as it would here.
///
/// One request to the worker holds at most [`Limits::MAX_DXF_BYTES`] and 1 KiB, its header
/// included, whatever `options` allow: a larger input is refused, naming what fits after the
/// header, and is not converted in this process instead.
pub fn decode_options(bytes: &[u8], options: LimitOptions) -> Result<(Vec<u8>, Vec<String>), String> {
    // Before starting a process, and so the same limit holds with or without one.
    if bytes.len() > options.max_dwg_bytes() {
        return super::dwg_to_dxf_noted_options(bytes, options);
    }
    let reply_limit = (options.max_dxf_bytes() as u64).saturating_add(MAX_NOTES_BYTES);
    match call(&request(DECODE, options, ""), bytes, reply_limit, "reading this file") {
        Some(reply) => reply?,
        None if in_process_allowed() => super::dwg_to_dxf_noted_options(bytes, options),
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
    encode_kept_noted_with(dxf, version, kept, Limits::DEFAULT)
}

/// [`encode_kept_noted`] within `limits` ([`super::dxf_to_dwg_noted_with`]).
pub fn encode_kept_noted_with(dxf: &[u8], version: &str, kept: Option<&str>, limits: Limits) -> Result<(Vec<u8>, super::Unwritten), String> {
    encode_kept_noted_options(dxf, version, kept, LimitOptions::fixed(limits))
}

/// [`encode_kept_noted`] within `options` ([`super::dxf_to_dwg_noted_options`]): saving a drawing
/// as DWG takes [`LimitOptions::for_saving`], so a drawing that opened can be saved.
///
/// The worker's request size bounds the DXF as in [`decode_options`], whatever `options` allow.
pub fn encode_kept_noted_options(
    dxf: &[u8],
    version: &str,
    kept: Option<&str>,
    options: LimitOptions,
) -> Result<(Vec<u8>, super::Unwritten), String> {
    if u8::try_from(version.len()).is_err() {
        return Err(super::unsupported(version));
    }
    // A kept version too long to send is unsupported by this bridge and changes nothing.
    let kept = kept.filter(|k| u8::try_from(k.len()).is_ok());
    // Before starting a process, and so the same limit holds with or without one: the size is
    // checked before anything is decoded.
    if dxf.len() > options.max_dxf_bytes() {
        return encode_here(dxf, version, kept, options);
    }
    let mut header = request(ENCODE, options, version);
    push_str(&mut header, kept.unwrap_or(""));
    match call(&header, dxf, MAX_DWG_REPLY, "writing this file") {
        Some(reply) => reply?.map(|(dwg, notes)| (dwg, unwritten_from(&notes))),
        None if in_process_allowed() => encode_here(dxf, version, kept, options),
        None => Err(NO_WORKER.to_string()),
    }
}

/// The conversion in this process.
fn encode_here(dxf: &[u8], version: &str, kept: Option<&str>, options: LimitOptions) -> Result<(Vec<u8>, super::Unwritten), String> {
    super::dxf_to_dwg_noted_options(dxf, version, kept, options)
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

/// Make the worker abort, as the third-party code can: what the tests prove isolation with.
#[doc(hidden)]
pub fn crash_worker_for_test() -> Result<(), String> {
    call(&request(CRASH, LimitOptions::fixed(Limits::DEFAULT), ""), &[], 1024, "testing").ok_or("no worker")??.map(|_| ())
}

fn request(op: u8, options: LimitOptions, version: &str) -> Vec<u8> {
    // What the options know of the free memory: its kind in one byte, the figure (or 0) before it.
    let (kind, free) = match options.memory() {
        FreeMemory::Fixed => (0, 0),
        FreeMemory::NotRead => (1, 0),
        FreeMemory::Read(free) => (2, free),
        FreeMemory::Set(free) => (3, free),
        FreeMemory::Budget(free) => (4, free),
    };
    let mut r = vec![PROTOCOL, op];
    r.extend((options.max_dwg_bytes() as u64).to_le_bytes());
    r.extend((options.max_dxf_bytes() as u64).to_le_bytes());
    r.extend(free.to_le_bytes());
    r.push(kind);
    r.extend((options.max_tags() as u64).to_le_bytes());
    push_str(&mut r, version);
    r
}

/// Whether a request of `header` and `payload` bytes fits what the worker reads ([`MAX_REQUEST`]).
/// A request carries no length of its own, so a longer one, which limits built by hand allow,
/// would reach the worker cut short instead of being refused.
fn fits_request(header: u64, payload: u64) -> bool {
    header.saturating_add(payload) <= MAX_REQUEST
}

/// Why a `payload` after a `header` is not sent, or `None` when it fits ([`fits_request`]). It
/// names what the worker takes after that header, [`MAX_REQUEST`] less the header, the same way in
/// both directions (a DWG to read, a DXF to write). That differs from the DXF limit by under 1 KiB,
/// so it is given in bytes: in megabytes the two would read the same.
fn too_long(header: u64, payload: u64, doing: &str) -> Option<String> {
    (!fits_request(header, payload)).then(|| {
        format!(
            "DWG: {} ({payload} bytes) is more than the worker accepts for {doing}: {} bytes at most, after the request's {header}-byte header",
            super::mb(payload),
            MAX_REQUEST.saturating_sub(header)
        )
    })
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
    let command = worker_command()?;
    if let Some(refusal) = too_long(header.len() as u64, payload.len() as u64, doing) {
        return Some(Err(refusal));
    }
    let (mut child, mut to_child, from_child) = match start(command) {
        Ok(started) => started,
        Err(e) => return Some(Err(e)),
    };
    let received = std::thread::scope(|scope| {
        // Written beside the read: a worker that replies before it has read everything, or dies,
        // must block neither side. A failed write shows up as the reply going wrong.
        let writer = start_thread(scope, "dwg-worker-write", move || {
            let _ = to_child.write_all(header).and_then(|()| to_child.write_all(payload));
        });
        let (tx, rx) = channel();
        let started = writer.and_then(|()| {
            start_thread(scope, "dwg-worker-read", move || {
                let mut reply = Vec::new();
                let read = from_child.take(reply_limit).read_to_end(&mut reply);
                let _ = tx.send(read.map(|_| reply));
            })
        });
        if let Err(e) = started {
            // Stopped before the scope ends: the scope waits for the writer, which can be blocked
            // on the pipe for as long as the worker runs.
            let _ = child.kill();
            return Err(e);
        }
        let received = rx.recv_timeout(TIMEOUT);
        if matches!(received, Err(RecvTimeoutError::Timeout)) {
            let _ = child.kill();
        }
        Ok(received)
    });
    let status = child.wait();
    let received = match received {
        Ok(received) => received,
        Err(e) => {
            log::warn!("DWG worker: can't start a thread for its pipes: {e}");
            return Some(Err(format!("the DWG worker could not start ({e}); nothing else is affected")));
        }
    };
    let stopped = || format!("the DWG worker stopped while {doing}; nothing else is affected");
    Some(match (received, status) {
        (Err(RecvTimeoutError::Timeout), _) => Err(format!("{doing} took too long, so the DWG worker was stopped; nothing else is affected")),
        (Ok(Ok(reply)), Ok(status)) if status.success() => parse_reply(reply).ok_or_else(stopped),
        _ => Err(stopped()),
    })
}

/// How to start the configured worker, or `None` when there is none.
fn worker_command() -> Option<Command> {
    let worker = WORKER.lock().ok()?;
    let worker = worker.as_ref()?;
    let mut c = Command::new(&worker.program);
    c.args(&worker.args);
    Some(c)
}

/// Starts the worker and gives its process with both of its pipes, or says why it can't. A worker
/// that is configured but can't run is never a reason to decode in this process.
fn start(mut command: Command) -> Result<(Child, ChildStdin, ChildStdout), String> {
    command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = command.spawn().map_err(|e| {
        log::warn!("DWG worker: can't start it: {e}");
        format!("the DWG worker could not start ({e}); nothing else is affected")
    })?;
    let (Some(to_child), Some(from_child)) = (child.stdin.take(), child.stdout.take()) else {
        let _ = child.kill();
        let _ = child.wait();
        return Err("the DWG worker could not start (no pipes); nothing else is affected".to_string());
    };
    Ok((child, to_child, from_child))
}

/// Starts a thread of `scope` that runs `work`, or gives the error of a system that has no thread
/// to spare, where `Scope::spawn` panics.
fn start_thread<'scope>(scope: &'scope std::thread::Scope<'scope, '_>, name: &str, work: impl FnOnce() + Send + 'scope) -> std::io::Result<()> {
    #[cfg(test)]
    tests::thread_refusal::check()?;
    std::thread::Builder::new().name(name.into()).spawn_scoped(scope, work).map(drop)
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

/// The options a request carries after its protocol byte and operation, as [`request`] writes
/// them: the two byte limits, the free memory with its kind, and the tag budget. Takes what it reads
/// off the front of `b`. `None` when they are cut short, or the kind is one it doesn't know.
fn take_options(b: &mut &[u8]) -> Option<LimitOptions> {
    let max_dwg_bytes = usize::try_from(take_u64(b)?).ok()?;
    let max_dxf_bytes = usize::try_from(take_u64(b)?).ok()?;
    let free = take_u64(b)?;
    let memory = match *take(b, 1)?.first()? {
        0 => FreeMemory::Fixed,
        1 => FreeMemory::NotRead,
        2 => FreeMemory::Read(free),
        3 => FreeMemory::Set(free),
        4 => FreeMemory::Budget(free),
        _ => return None,
    };
    let max_tags = usize::try_from(take_u64(b)?).ok()?;
    Some(LimitOptions { limits: Limits { max_dwg_bytes, max_dxf_bytes }, memory, max_tags })
}

/// What a request asks for, or why it can't be served.
fn handle(mut b: &[u8]) -> Reply {
    let bad = || "the DWG worker got a request it can't read (a different bridge version?)".to_string();
    if take(&mut b, 1).and_then(<[u8]>::first) != Some(&PROTOCOL) {
        return Err(bad());
    }
    let op = take(&mut b, 1).and_then(<[u8]>::first).copied().ok_or_else(bad)?;
    let options = take_options(&mut b).ok_or_else(bad)?;
    let version_len = take(&mut b, 1).and_then(<[u8]>::first).copied().ok_or_else(bad)?;
    let version = take(&mut b, usize::from(version_len)).and_then(|v| std::str::from_utf8(v).ok()).ok_or_else(bad)?;
    match op {
        DECODE => super::dwg_to_dxf_noted_options(b, options),
        ENCODE => {
            // The version the DXF's carried-over groups were read from; empty for none.
            let kept_len = take(&mut b, 1).and_then(<[u8]>::first).copied().ok_or_else(bad)?;
            let kept = take(&mut b, usize::from(kept_len)).and_then(|v| std::str::from_utf8(v).ok()).ok_or_else(bad)?;
            encode_here(b, version, (!kept.is_empty()).then_some(kept), options)
                .map(|(dwg, left_out)| (dwg, left_out.iter().map(|(kind, n)| format!("{kind}\t{n}")).collect()))
        }
        CRASH => std::process::abort(),
        _ => Err(bad()),
    }
}

/// Read one request of at most `max` bytes from `input`. A longer one is refused rather than cut
/// short: a request carries no length, so a prefix would reach [`handle`] as if it were whole.
fn read_request(input: impl Read, max: u64) -> Result<Vec<u8>, String> {
    let mut request = Vec::new();
    input.take(max.saturating_add(1)).read_to_end(&mut request).map_err(|e| format!("the DWG worker could not read its request: {e}"))?;
    if u64::try_from(request.len()).is_ok_and(|n| n > max) {
        return Err(format!("the DWG worker got a request longer than the {} it accepts", super::mb(max)));
    }
    Ok(request)
}

/// Serves one request. The exit code is 0 unless the reply couldn't be sent.
fn serve(input: impl Read, mut output: impl Write + Send + 'static) -> i32 {
    match read_request(input, MAX_REQUEST) {
        Ok(request) if stream::asked(&request) => stream::serve(request, output),
        request => i32::from(write_reply(&mut output, request.and_then(|request| handle(&request))).is_err()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Collects a reply from a worker that owns its writer.
    #[derive(Clone, Default)]
    pub(super) struct SharedOutput(std::sync::Arc<Mutex<Vec<u8>>>);

    impl SharedOutput {
        pub(super) fn bytes(&self) -> Vec<u8> {
            self.0.lock().unwrap().clone()
        }
    }

    impl Write for SharedOutput {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().write(b)
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    /// Lets a test refuse the threads that [`start_thread`] starts for this thread after the first
    /// few.
    pub(super) mod thread_refusal {
        use std::cell::Cell;

        thread_local! {
            /// How many more threads this thread may start; `None` refuses none.
            static ALLOWED: Cell<Option<usize>> = const { Cell::new(None) };
        }

        pub(in super::super) fn check() -> std::io::Result<()> {
            let Some(left) = ALLOWED.get() else { return Ok(()) };
            if left == 0 {
                return Err(std::io::Error::other("thread refused by the test"));
            }
            ALLOWED.set(Some(left - 1));
            Ok(())
        }

        /// Refuses this thread's starts after the first `allowed`.
        #[cfg(unix)]
        pub(in super::super) fn after(allowed: usize) {
            ALLOWED.set(Some(allowed));
        }
    }

    /// Held by a test that sets the worker of this process, or needs none to be set.
    static WORKER_IN_USE: Mutex<()> = Mutex::new(());

    /// Gives the process-wide worker to one test at a time. After it no worker is set and a
    /// conversion in this process is not allowed.
    pub(super) struct OnlyWorker {
        _turn: std::sync::MutexGuard<'static, ()>,
    }

    impl OnlyWorker {
        pub(super) fn new() -> Self {
            Self { _turn: WORKER_IN_USE.lock().unwrap_or_else(std::sync::PoisonError::into_inner) }
        }
    }

    impl Drop for OnlyWorker {
        fn drop(&mut self) {
            if let Ok(mut worker) = WORKER.lock() {
                *worker = None;
            }
            IN_PROCESS.store(false, Ordering::Relaxed);
        }
    }

    fn wire(reply: Reply) -> Vec<u8> {
        let mut out = Vec::new();
        write_reply(&mut out, reply).unwrap();
        out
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
        let short = self::request(ENCODE, LimitOptions::fixed(Limits::DEFAULT), "AC1032");
        assert_eq!(handle(&short).unwrap_err(), bad);
        for kept in ["", "AC1032"] {
            let mut request = self::request(ENCODE, LimitOptions::fixed(Limits::DEFAULT), "AC1032");
            push_str(&mut request, kept);
            request.extend(b"not a drawing");
            let err = handle(&request).unwrap_err();
            assert_ne!(err, bad, "kept {kept:?}");
        }
    }

    /// Every field of the limits reaches the worker: a DXF one byte over its limit is refused
    /// there, with the memory note for what the limits knew of the memory and none for fixed
    /// limits. A kind byte other than 0 to 4 is a request it can't read.
    #[test]
    fn the_limits_reach_the_worker_whole() {
        let dxf = b"0\nEOF\n";
        let limits = Limits { max_dxf_bytes: dxf.len() - 1, ..Limits::DEFAULT };
        for memory in [FreeMemory::Fixed, FreeMemory::NotRead, FreeMemory::Read(64 << 30), FreeMemory::Set(64 << 30), FreeMemory::Budget(64 << 30)] {
            let mut request = self::request(ENCODE, LimitOptions { memory, ..LimitOptions::fixed(limits) }, "AC1032");
            push_str(&mut request, "");
            request.extend(dxf);
            let e = handle(&request).unwrap_err();
            assert!(e.contains("larger than the"), "{e}");
            // A 32-bit build's limit is always the default, so no memory note is shown there.
            let shown = memory != FreeMemory::Fixed && cfg!(target_pointer_width = "64");
            assert_eq!(e.contains(crate::MEMORY_ENV), shown, "{e}");
        }
        let mut odd = self::request(DECODE, LimitOptions::fixed(Limits::DEFAULT), "");
        odd[2 + 3 * 8] = 5;
        assert_eq!(handle(&odd).unwrap_err(), "the DWG worker got a request it can't read (a different bridge version?)");
    }

    /// The options reach the worker whole: a request carries the two byte limits, the free memory
    /// with its kind, and the tag budget, and reads back to the same options, for fixed limits and
    /// for each kind of memory. The version follows them.
    #[test]
    fn the_options_round_trip_through_a_request() {
        let fixed = LimitOptions::fixed(Limits::DEFAULT);
        let mut all = vec![fixed, LimitOptions::for_memory(64 << 30), LimitOptions::following(FreeMemory::NotRead)];
        for memory in [FreeMemory::Read(64 << 30), FreeMemory::Set(4 << 30), FreeMemory::Budget(48 << 30)] {
            all.push(LimitOptions { memory, ..fixed });
        }
        for options in all {
            let request = self::request(DECODE, options, "AC1032");
            let mut b = &request[2..];
            assert_eq!(take_options(&mut b), Some(options), "{options:?}");
            assert_eq!(b.len(), 1 + "AC1032".len(), "the version's length and text follow the options");
        }
    }

    /// A request longer than the worker reads is refused before it is sent, never cut short; the
    /// largest DXF with both version strings at their longest still fits.
    #[test]
    fn a_request_longer_than_the_worker_reads_is_refused() {
        assert!(fits_request(547, Limits::MAX_DXF_BYTES));
        assert!(!fits_request(547, Limits::MAX_DXF_BYTES + 1024));
        assert!(!fits_request(u64::MAX, 1), "no overflow");
    }

    /// The refusal names what the worker takes after the request's own header, for a DWG to read
    /// and for a DXF to write, rather than the DXF limit.
    #[test]
    fn a_refused_request_names_what_fits_after_its_header() {
        let fixed = LimitOptions::fixed(Limits::DEFAULT);
        let decode = self::request(DECODE, fixed, "").len() as u64;
        let mut encode = self::request(ENCODE, fixed, &" ".repeat(255));
        push_str(&mut encode, &" ".repeat(255));
        let encode = encode.len() as u64;
        assert_eq!(encode, 547, "both version strings at their longest");
        for (header, doing) in [(decode, "reading this file"), (encode, "writing this file")] {
            let fits = MAX_REQUEST - header;
            assert_eq!(too_long(header, fits, doing), None, "{doing}");
            let e = too_long(header, fits + 1, doing).unwrap_or_default();
            assert!(e.contains(&format!("for {doing}: {fits} bytes at most, after the request's {header}-byte header")), "{e}");
            assert!(e.contains(&format!("({} bytes)", fits + 1)), "{e}");
        }
        assert_ne!(MAX_REQUEST - decode, Limits::MAX_DXF_BYTES, "not the DXF limit");
    }

    /// A request the worker receives longer than it reads is refused, not handed over cut short:
    /// the prefix would be taken for the whole request.
    #[test]
    fn a_request_received_longer_than_the_worker_reads_is_refused() {
        assert_eq!(read_request(&b"abc"[..], 3).unwrap(), b"abc");
        assert!(read_request(&b"abcd"[..], 3).unwrap_err().contains("longer than"));
    }

    /// A conversion is refused rather than run here, and a worker that cannot start is an error:
    /// neither case may turn into decoding a (possibly hostile) file in this process.
    #[test]
    fn a_conversion_is_refused_without_a_worker_and_never_falls_back_to_this_process() {
        let _only = OnlyWorker::new();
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

    /// A worker whose pipe threads can't start is stopped and reported, whether the system refuses
    /// the writer or only the reader. The conversion never runs here instead.
    #[cfg(unix)]
    #[test]
    fn a_worker_without_its_pipe_threads_is_stopped_and_reported() {
        let _only = OnlyWorker::new();
        allow_in_process();
        // It reads nothing and runs for longer than the test waits.
        use_worker(PathBuf::from("sleep"), vec!["120".into()]);
        for allowed in [0, 1] {
            let (tx, rx) = channel();
            std::thread::spawn(move || {
                thread_refusal::after(allowed);
                // More than a pipe holds, so a writer that did start is still writing.
                let _ = tx.send(decode(&vec![0; 1 << 20], Limits::DEFAULT));
            });
            // The deadline only keeps a worker that is never stopped from holding the test up.
            let answer = rx.recv_timeout(Duration::from_secs(60)).expect("the worker was not stopped");
            let error = answer.unwrap_err();
            assert!(error.contains("could not start (thread refused by the test)"), "{allowed} threads allowed: {error}");
        }
    }

    #[test]
    fn serving_reports_a_decode_failure_as_a_reply() {
        let mut request = self::request(DECODE, LimitOptions::fixed(Limits::DEFAULT), "");
        request.extend(b"AC1032 not really a drawing");
        let out = SharedOutput::default();
        assert_eq!(serve(&request[..], out.clone()), 0);
        let reply = out.bytes();
        assert!(matches!(parse_reply(reply.clone()), Some(Err(_))), "{reply:?}");
    }
}
