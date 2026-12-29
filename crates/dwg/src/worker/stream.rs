//! A DWG read whose DXF goes to a writer of the caller as the worker makes it.
//!
//! The request is `PROTOCOL`, `DECODE_TO`, the two limits and the DWG, sent in parts as every
//! request is. The reply is a run of frames: progress while the DWG is read, then the DXF in
//! pieces, then the notes, or a message instead when something fails.

use std::io::{Read, Seek, SeekFrom, Write};
use std::ops::ControlFlow;
use std::process::{Child, ChildStdout, ExitStatus};
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, sync_channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use super::{
    BAD_REQUEST, DWG_STEP, EXIT_WAIT, MAX_NOTES_BYTES, MAX_PART, NO_WORKER, PROTOCOL, Started, Unsent, cut_short, in_process_allowed, no_thread,
    send_request, start, start_thread, take_u64, time_limit, worker_command,
};
use crate::native::{ReadProgress, Stopped, dwg_to_dxf_streamed};
use crate::{StreamError, StreamLimits, StreamProgress};

/// The operation byte of this request.
const DECODE_TO: u8 = 3;
/// The bytes of the request before the DWG.
const HEADER: usize = 18;

/// The kinds of frame. A failure has the byte an ordinary reply starts with when it is an error, so
/// the refusal of a worker of another version is read as one.
const DONE: u8 = 0;
const FAILED: u8 = 1;
const DATA: u8 = 2;
const PROGRESS: u8 = 3;
/// The most DXF in one frame.
const MAX_FRAME: usize = 1 << 20;
/// How many frames wait for the caller's writer before the worker has to.
const WAITING: usize = 4;
/// How often `watch` is asked while nothing arrives.
const TICK: Duration = Duration::from_millis(50);
/// What the worker does, for its errors.
const DOING: &str = "reading this file";

/// Reads the DWG in `source` from its start and always writes ASCII DXF to `out`. It has no binary
/// fallback, so [`super::decode`] can return binary DXF at a byte limit where this fails.
/// Neither process holds the whole DXF. Write it to a file to read it with
/// `craft_dxf::parts::PartReader`. The worker still holds the DWG and acadrust's drawing of it.
/// Returns the notes on what the read left out.
///
/// `watch` is told how far the read is, at least every 50 milliseconds while a worker runs. When it
/// answers [`ControlFlow::Break`] the worker is stopped and the result is [`StreamError::Canceled`].
/// It is called, and `out` written, on the calling thread. `source` is read on another one, and a
/// read of it that has begun is waited for, also after a cancel or an error: with a source that can
/// block, such as a file on a network volume that went away, this returns only when that read does.
/// The worker may run for 30 minutes for each 512 MiB of DWG, a started one counted whole. A blocking
/// write to `out` delays cancellation and enforcement of that time until the write returns.
///
/// Like [`super::decode`], this is refused with no worker configured unless
/// [`super::allow_in_process`] was called, and a configured worker that can't start is an error. A
/// conversion in this process can be canceled only while it writes.
///
/// # Errors
///
/// Returns an error when `source` or `out` fails, the DWG can't be read or converted, a limit is
/// exceeded, the worker stops or runs out of time, or `watch` stops the read. The message names
/// lack of memory when the worker reports a failed allocation, or gives it as a possible reason
/// when SIGKILL stops the worker. What was written to `out` before an error is not a whole drawing.
pub fn decode_to<S: Read + Seek + Send>(
    mut source: S,
    limits: StreamLimits,
    out: &mut impl Write,
    mut watch: impl FnMut(StreamProgress) -> ControlFlow<()>,
) -> Result<Vec<String>, StreamError> {
    let size = source.seek(SeekFrom::End(0))?;
    source.seek(SeekFrom::Start(0))?;
    // Before a process is started, and so the same limit holds with or without one.
    if size > limits.max_dwg_bytes {
        return Err(StreamError::Failed(crate::dwg_too_large(size, limits.max_dwg_bytes)));
    }
    if watch(StreamProgress::Reading(0)).is_break() {
        return Err(StreamError::Canceled);
    }
    let Some(command) = worker_command() else {
        if !in_process_allowed() {
            return Err(StreamError::Failed(NO_WORKER.to_string()));
        }
        return decode_here(source, size, limits, out, watch);
    };
    let header = request(limits);
    let Started { child, mut to_child, from_child, errors } = start(command).map_err(StreamError::Failed)?;
    let unread = Mutex::new(None);
    // How the worker ended, when that is why there is no whole reply.
    let mut ended = None;
    let read = std::thread::scope(|scope| {
        // Dropped before the scope waits for its threads, also when `watch` or `out` panics: with
        // the worker gone, no thread can stay blocked on its pipe.
        let mut worker = Running(child);
        let (frames, arrived) = sync_channel(WAITING);
        let unread = &unread;
        start_thread(scope, "dwg-worker-write", move || {
            // The error is there before the pipe closes, and so before the worker can answer the
            // request that was cut short. A failed write shows up as the reply going wrong.
            if let Err(Unsent::Input(e)) = send_request(&mut to_child, &header, source, size, MAX_PART) {
                *unread.lock().unwrap_or_else(PoisonError::into_inner) = Some(e);
            }
        })
        .and_then(|()| start_thread(scope, "dwg-worker-read", move || receive(from_child, &frames)))
        .map_err(|e| StreamError::Failed(no_thread(&e)))?;
        let mut run = Run::new(watch, time_limit(size, DWG_STEP));
        let relayed = relay(&arrived, unread, Sizes { dwg: size, max_dxf: limits.max_dxf_bytes }, out, &mut run);
        // The worker exits once it has sent its last frame, and with an error if that went wrong. One
        // whose reply ends early has most likely exited, and how says why.
        let asked = Instant::now();
        let broken = match &relayed {
            Ok(_) => false,
            Err(e) if is_stopped(e) => true,
            Err(_) => return relayed,
        };
        loop {
            match worker.0.try_wait() {
                Ok(Some(status)) if status.success() => return relayed,
                Ok(None) if !broken || asked.elapsed() < EXIT_WAIT => std::thread::sleep(EXIT_TICK),
                status => {
                    ended = status.ok().flatten();
                    return Err(stopped());
                }
            }
            run.check()?;
        }
    });
    read.map_err(|e| if is_stopped(&e) { stopped_by(ended, errors.starved()) } else { e })
}

/// How often the worker is asked whether it has exited.
const EXIT_TICK: Duration = Duration::from_millis(5);

/// The error of a worker without a whole reply, before it is known how it ended.
fn stopped() -> StreamError {
    stopped_by(None, false)
}

/// The error of a worker without a whole reply that ended with `status`, or `starved` of memory.
fn stopped_by(status: Option<ExitStatus>, starved: bool) -> StreamError {
    StreamError::Failed(super::stopped(DOING, status, starved))
}

/// Whether `e` is [`stopped`]'s.
fn is_stopped(e: &StreamError) -> bool {
    matches!((e, stopped()), (StreamError::Failed(why), StreamError::Failed(stopped)) if *why == stopped)
}

/// How far a worker is, and since when it runs.
struct Run<W> {
    watch: W,
    began: Instant,
    limit: Duration,
    read: u16,
    written: u64,
}

impl<W: FnMut(StreamProgress) -> ControlFlow<()>> Run<W> {
    fn new(watch: W, limit: Duration) -> Self {
        Self { watch, began: Instant::now(), limit, read: 0, written: 0 }
    }

    /// Asks `watch`, and whether the worker has run for too long.
    fn check(&mut self) -> Result<(), StreamError> {
        let progress = if self.written == 0 { StreamProgress::Reading(self.read) } else { StreamProgress::Writing(self.written) };
        if (self.watch)(progress).is_break() {
            return Err(StreamError::Canceled);
        }
        if self.began.elapsed() >= self.limit {
            return Err(StreamError::Failed(format!("{DOING} took too long, so the DWG worker was stopped; nothing else is affected")));
        }
        Ok(())
    }
}

/// The worker's process, stopped when this goes.
struct Running(Child);

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn request(limits: StreamLimits) -> Vec<u8> {
    let mut r = vec![PROTOCOL, DECODE_TO];
    r.extend(limits.max_dwg_bytes.to_le_bytes());
    r.extend(limits.max_dxf_bytes.to_le_bytes());
    r
}

/// A piece of the reply.
#[derive(Debug, PartialEq)]
enum Frame {
    Progress(u16),
    Data(Vec<u8>),
    Done(Vec<String>),
    Failed(String),
}

/// Hands on the worker's frames up to the last one, or to one it can't read.
fn receive(mut from_child: ChildStdout, frames: &SyncSender<Frame>) {
    while let Some(frame) = read_frame(&mut from_child) {
        let last = matches!(frame, Frame::Done(_) | Frame::Failed(_));
        if frames.send(frame).is_err() || last {
            return;
        }
    }
}

fn read_array<const N: usize>(from: &mut impl Read) -> Option<[u8; N]> {
    let mut bytes = [0; N];
    from.read_exact(&mut bytes).ok()?;
    Some(bytes)
}

/// The next frame, or `None` when what follows is not a whole one. It comes from a process that
/// handled a possibly hostile file, so its lengths are bounded before anything is allocated.
fn read_frame(from: &mut impl Read) -> Option<Frame> {
    let [kind] = read_array(from)?;
    match kind {
        PROGRESS => Some(u16::from_le_bytes(read_array(from)?)).filter(|value| *value <= 1000).map(Frame::Progress),
        DATA => {
            let n = usize::try_from(u32::from_le_bytes(read_array(from)?)).ok().filter(|n| *n <= MAX_FRAME)?;
            let mut data = vec![0; n];
            from.read_exact(&mut data).ok()?;
            Some(Frame::Data(data))
        }
        DONE => {
            let count = u32::from_le_bytes(read_array(from)?);
            let mut left = MAX_NOTES_BYTES;
            let mut notes = Vec::new();
            for _ in 0..count {
                let n = u64::from(u32::from_le_bytes(read_array(from)?));
                left = left.checked_sub(n + 4)?;
                let mut note = Vec::new();
                from.by_ref().take(n).read_to_end(&mut note).ok()?;
                if note.len() as u64 != n {
                    return None;
                }
                notes.push(String::from_utf8_lossy(&note).into_owned());
            }
            from.read_exact(&mut [0]).is_err_and(|e| e.kind() == std::io::ErrorKind::UnexpectedEof).then_some(Frame::Done(notes))
        }
        FAILED => {
            let mut why = Vec::new();
            from.by_ref().take(MAX_NOTES_BYTES).read_to_end(&mut why).ok()?;
            Some(Frame::Failed(String::from_utf8_lossy(&why).into_owned()))
        }
        _ => None,
    }
}

/// The size of the DWG and the most DXF taken from the worker, in bytes.
#[derive(Clone, Copy)]
struct Sizes {
    dwg: u64,
    max_dxf: u64,
}

/// Writes the DXF in the frames to `out` until the last frame.
fn relay(
    arrived: &Receiver<Frame>,
    unread: &Mutex<Option<std::io::Error>>,
    sizes: Sizes,
    out: &mut impl Write,
    run: &mut Run<impl FnMut(StreamProgress) -> ControlFlow<()>>,
) -> Result<Vec<String>, StreamError> {
    loop {
        run.check()?;
        let frame = arrived.recv_timeout(TICK);
        if let Some(e) = unread.lock().unwrap_or_else(PoisonError::into_inner).take() {
            return Err(StreamError::Io(e));
        }
        match frame {
            Ok(Frame::Progress(thousandths)) => run.read = run.read.max(thousandths),
            Ok(Frame::Data(data)) => {
                run.written = run.written.saturating_add(data.len() as u64);
                if run.written > sizes.max_dxf {
                    return Err(StreamError::Failed(crate::dxf_too_large(sizes.dwg, sizes.max_dxf)));
                }
                out.write_all(&data)?;
            }
            Ok(Frame::Done(_)) if run.written == 0 => return Err(stopped()),
            Ok(Frame::Done(notes)) => {
                out.flush()?;
                return Ok(notes);
            }
            Ok(Frame::Failed(why)) => return Err(StreamError::Failed(why)),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return Err(stopped()),
        }
    }
}

/// The caller's writer when the conversion runs in this process: asks `watch` before each write.
struct Watched<'w, O, W> {
    out: &'w mut O,
    watch: W,
    written: u64,
    canceled: bool,
}

impl<O: Write, W: FnMut(StreamProgress) -> ControlFlow<()>> Write for Watched<'_, O, W> {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        if (self.watch)(StreamProgress::Writing(self.written)).is_break() {
            self.canceled = true;
            return Err(std::io::Error::other("canceled"));
        }
        let n = self.out.write(b)?;
        self.written = self.written.saturating_add(n as u64);
        Ok(n)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.out.flush()
    }
}

/// The conversion in this process.
fn decode_here(
    source: impl Read,
    size: u64,
    limits: StreamLimits,
    out: &mut impl Write,
    watch: impl FnMut(StreamProgress) -> ControlFlow<()>,
) -> Result<Vec<String>, StreamError> {
    let mut dwg = Vec::new();
    source.take(size).read_to_end(&mut dwg)?;
    if (dwg.len() as u64) < size {
        return Err(cut_short().into());
    }
    let mut out = Watched { out, watch, written: 0, canceled: false };
    let written = dwg_to_dxf_streamed(dwg, 0, limits, &mut out, None);
    written.map_err(|stopped| match stopped {
        Stopped::Writer(_) if out.canceled => StreamError::Canceled,
        Stopped::Writer(e) => StreamError::Io(e),
        Stopped::Failed(why) => StreamError::Failed(why),
    })
}

/// Whether a request the worker read is for [`serve`].
pub(super) fn asked(request: &[u8]) -> bool {
    request.starts_with(&[PROTOCOL, DECODE_TO])
}

/// The worker's side of [`decode_to`]: answers `request` on `output`. The exit code is 0 unless the
/// answer couldn't be sent.
pub(super) fn serve<O: Write + Send + 'static>(request: Vec<u8>, output: O) -> i32 {
    let output = Arc::new(Mutex::new(output));
    let answer = convert(request, &output);
    let sent = match answer {
        Ok(notes) => send(&output, &done(&notes), &[]),
        Err(Stopped::Failed(why)) => send(&output, &[FAILED], why.as_bytes()),
        Err(Stopped::Writer(e)) => Err(e),
    };
    i32::from(sent.is_err())
}

fn convert<O: Write + Send + 'static>(request: Vec<u8>, output: &Arc<Mutex<O>>) -> Result<Vec<String>, Stopped> {
    let mut b = request.get(2..).unwrap_or_default();
    let (Some(max_dwg_bytes), Some(max_dxf_bytes)) = (take_u64(&mut b), take_u64(&mut b)) else {
        return Err(Stopped::Failed(BAD_REQUEST.to_string()));
    };
    let limits = StreamLimits { max_dwg_bytes, max_dxf_bytes };
    let size = b.len() as u64;
    if size > limits.max_dwg_bytes {
        return Err(Stopped::Failed(crate::dwg_too_large(size, limits.max_dwg_bytes)));
    }
    let progress: ReadProgress = {
        let output = Arc::clone(output);
        // Progress that can't be sent is dropped: the DXF then can't be sent either.
        Arc::new(move |thousandths: u16| drop(send(&output, &[PROGRESS], &thousandths.to_le_bytes())))
    };
    dwg_to_dxf_streamed(request, HEADER, limits, &mut DataFrames(output), Some(progress))
}

/// The last frame of a read that worked.
fn done(notes: &[String]) -> Vec<u8> {
    let mut frame = vec![DONE];
    let mut sent = Vec::new();
    let mut count = 0u32;
    for note in notes {
        let Ok(n) = u32::try_from(note.len()) else { continue };
        sent.extend(n.to_le_bytes());
        sent.extend(note.as_bytes());
        count = count.saturating_add(1);
    }
    frame.extend(count.to_le_bytes());
    frame.extend(sent);
    frame
}

/// Writes one frame whole: the reader of the DWG may report progress from several threads.
fn send(output: &Mutex<impl Write>, head: &[u8], body: &[u8]) -> std::io::Result<()> {
    let mut output = output.lock().unwrap_or_else(PoisonError::into_inner);
    output.write_all(head)?;
    output.write_all(body)?;
    output.flush()
}

/// Sends what is written to it as [`DATA`] frames.
struct DataFrames<'o, O>(&'o Mutex<O>);

impl<O: Write> Write for DataFrames<'_, O> {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        let data = b.get(..b.len().min(MAX_FRAME)).unwrap_or_default();
        let mut head = vec![DATA];
        head.extend(u32::try_from(data.len()).unwrap_or(0).to_le_bytes());
        send(self.0, &head, data)?;
        Ok(data.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::io::{Cursor, ErrorKind};

    #[cfg(unix)]
    use super::super::tests::thread_refusal;
    use super::super::tests::{OnlyWorker, SharedOutput, sent};
    use super::super::{TIMEOUT, allow_in_process, decode, serve as serve_request, use_worker};
    use super::*;
    use crate::{Limits, dxf_to_dwg};

    fn dwg() -> Vec<u8> {
        dxf_to_dwg(b"  0\nSECTION\n  2\nHEADER\n  9\n$ACADVER\n  1\nAC1032\n  0\nENDSEC\n  0\nEOF\n").unwrap()
    }

    /// The worker's reply to `dwg`.
    fn reply(limits: StreamLimits, dwg: &[u8]) -> Vec<u8> {
        let request = [request(limits), dwg.to_vec()].concat();
        serve_reply(&request)
    }

    fn serve_reply(request: &[u8]) -> Vec<u8> {
        let output = SharedOutput::default();
        assert_eq!(serve_request(&sent(request)[..], output.clone()), 0);
        output.bytes()
    }

    /// The frames of `reply`, as the calling process gets them.
    fn relayed(
        mut reply: &[u8],
        max_dxf: u64,
        out: &mut impl Write,
        watch: impl FnMut(StreamProgress) -> ControlFlow<()>,
    ) -> Result<Vec<String>, StreamError> {
        let (frames, arrived) = std::sync::mpsc::channel();
        while let Some(frame) = read_frame(&mut reply) {
            frames.send(frame).unwrap();
        }
        drop(frames);
        relay(&arrived, &Mutex::new(None), Sizes { dwg: 1, max_dxf }, out, &mut Run::new(watch, TIMEOUT))
    }

    fn go_on(_: StreamProgress) -> ControlFlow<()> {
        ControlFlow::Continue(())
    }

    fn stop_while_writing(p: StreamProgress) -> ControlFlow<()> {
        if matches!(p, StreamProgress::Writing(_)) { ControlFlow::Break(()) } else { ControlFlow::Continue(()) }
    }

    #[test]
    fn a_reply_holds_the_dxf_that_decode_returns() {
        let _only = OnlyWorker::new();
        allow_in_process();
        let dwg = dwg();
        let whole = decode(&dwg, Limits::DEFAULT).unwrap();
        let (mut out, mut seen) = (Vec::new(), Vec::new());
        let notes = relayed(&reply(StreamLimits::default(), &dwg), u64::MAX, &mut out, |p| {
            seen.push(p);
            ControlFlow::Continue(())
        });
        assert_eq!((out, notes.unwrap()), whole);
        assert!(seen.iter().any(|p| matches!(p, StreamProgress::Reading(done) if *done > 0)), "{seen:?}");
        assert!(matches!(seen.last(), Some(StreamProgress::Writing(_))), "{seen:?}");
        // And without a worker.
        let mut here = Vec::new();
        let notes = decode_to(Cursor::new(&dwg), StreamLimits::default(), &mut here, |_| ControlFlow::Continue(())).unwrap();
        assert_eq!((here, notes), whole);
    }

    #[test]
    fn a_read_stops_when_it_is_canceled_or_over_a_limit() {
        let _only = OnlyWorker::new();
        allow_in_process();
        let dwg = dwg();
        let read = |limits, watch: fn(StreamProgress) -> ControlFlow<()>| decode_to(Cursor::new(&dwg), limits, &mut Vec::new(), watch).unwrap_err();
        let whole = StreamLimits::default();
        assert!(matches!(read(whole, |_| ControlFlow::Break(())), StreamError::Canceled));
        assert!(matches!(read(whole, stop_while_writing), StreamError::Canceled));
        let small = StreamLimits { max_dwg_bytes: 10, ..whole };
        assert!(matches!(read(small, go_on), StreamError::Failed(why) if why.contains("larger than")));
        let short = StreamLimits { max_dxf_bytes: 10, ..whole };
        assert!(matches!(read(short, go_on), StreamError::Failed(why) if why.contains("(the limit)")));
        // The worker holds itself to the same limits, and its reply is held to them again.
        for limits in [small, short] {
            assert!(matches!(relayed(&reply(limits, &dwg), u64::MAX, &mut Vec::new(), go_on), Err(StreamError::Failed(_))));
        }
        let long = reply(whole, &dwg);
        assert!(matches!(relayed(&long, 10, &mut Vec::new(), go_on), Err(StreamError::Failed(why)) if why.contains("(the limit)")));
    }

    /// [`dwg`] with a section map that has one section, its classes, declared to unpack to `size`
    /// bytes and to have no pages. The reader checks the size against its limit first, and then
    /// refuses a section larger than its pages, before it allocates anything.
    fn dwg_with_section(size: u64) -> Vec<u8> {
        let mut map = Vec::new();
        for n in [1i32, 2, 0x7400, 0, 1] {
            map.extend(n.to_le_bytes());
        }
        map.extend(size.to_le_bytes());
        for n in [0i32, 0x7400, 1, 2, 1, 0] {
            map.extend(n.to_le_bytes());
        }
        let mut name = [0; 64];
        name[..12].copy_from_slice(b"AcDb:Classes");
        map.extend(name);
        // The page's header: its kind, its two sizes and 0 for data that is not compressed.
        let kind = 0x4163_003bi32.to_le_bytes();
        let len = i32::try_from(map.len()).unwrap().to_le_bytes();
        let mut page = [kind, len, len, [0; 4], [0; 4]].concat();
        page.extend(&map);
        let (low, high) = page.iter().fold((0u32, 0u32), |(low, high), byte| {
            let low = (low + u32::from(*byte)) % 0xfff1;
            (low, (high + low) % 0xfff1)
        });
        page[16..20].copy_from_slice(&(high << 16 | low).to_le_bytes());
        let mut dwg = dwg();
        let at = dwg.windows(4).position(|bytes| bytes == kind).unwrap();
        dwg[at..at + page.len()].copy_from_slice(&page);
        dwg
    }

    #[test]
    fn a_section_may_unpack_to_more_when_the_dwg_may_be_larger() {
        let _only = OnlyWorker::new();
        allow_in_process();
        const MIB: u64 = 1 << 20;
        let largest = isize::MAX.unsigned_abs() as u64;
        // The DWG limit, and the most a section may unpack to.
        let limits = [(MIB, 1024 * MIB), (512 * MIB, 1024 * MIB), (1024 * MIB, 2048 * MIB), (usize::MAX as u64, u64::MAX)];
        for (max_dwg_bytes, most, size) in limits.into_iter().flat_map(|(max_dwg_bytes, most)| {
            let most = most.min(largest);
            [(max_dwg_bytes, most, most), (max_dwg_bytes, most, most + 1)]
        }) {
            let dwg = dwg_with_section(size);
            let limits = StreamLimits { max_dwg_bytes, ..StreamLimits::default() };
            let whole = Limits { max_dwg_bytes: usize::try_from(max_dwg_bytes).unwrap(), ..Limits::DEFAULT };
            let expected = if size > most {
                format!("size {size} is outside the accepted range 0..={most} ")
            } else {
                format!("size {size} exceeds its 0 page(s)")
            };
            for error in [
                decode(&dwg, whole).unwrap_err(),
                decode_to(Cursor::new(&dwg), limits, &mut Vec::new(), go_on).unwrap_err().to_string(),
                relayed(&reply(limits, &dwg), u64::MAX, &mut Vec::new(), go_on).unwrap_err().to_string(),
            ] {
                assert!(error.contains(&expected), "a DWG limit of {max_dwg_bytes}: {error}");
            }
        }
    }

    #[test]
    fn a_reply_cut_short_or_made_up_is_not_a_drawing() {
        let whole = [&[DATA, 2, 0, 0, 0, b'h', b'i'][..], &done(&["note".to_string()])].concat();
        assert_eq!(relayed(&whole, 2, &mut Vec::new(), go_on).unwrap(), ["note"]);
        for n in 0..whole.len() {
            assert!(relayed(&whole[..n], 2, &mut Vec::new(), go_on).is_err(), "cut at {n}");
        }
        let trailing = [&whole[..], b"x"].concat();
        let empty_data = [&[DATA, 0, 0, 0, 0][..], &done(&[])].concat();
        for bad in [done(&[]), empty_data, trailing] {
            let err = relayed(&bad, 2, &mut Vec::new(), go_on).unwrap_err();
            assert_eq!(err.to_string(), stopped().to_string());
        }
        assert_eq!(read_frame(&mut &[PROGRESS, 0xe8, 3][..]), Some(Frame::Progress(1000)));
        assert_eq!(read_frame(&mut &[PROGRESS, 0xe9, 3][..]), None);
        assert_eq!(read_frame(&mut &[DATA, 0xff, 0xff, 0xff, 0xff][..]), None, "a frame longer than any the worker sends");
        assert_eq!(read_frame(&mut &[DONE, 1, 0, 0, 0, 0xff, 0xff, 0xff, 0xff][..]), None, "a note longer than all may be");
        // What a worker of another version answers.
        assert_eq!(read_frame(&mut &b"\x01no"[..]), Some(Frame::Failed("no".to_string())));
    }

    #[test]
    fn a_stream_request_with_a_short_header_is_refused() {
        let header = request(StreamLimits::default());
        for end in 2..HEADER {
            let reply = serve_reply(&header[..end]);
            assert!(matches!(read_frame(&mut reply.as_slice()), Some(Frame::Failed(why)) if why.contains("request it can't read")));
        }
    }

    #[test]
    fn a_read_past_its_deadline_fails() {
        let error = Run::new(go_on, Duration::ZERO).check().unwrap_err();
        assert!(matches!(error, StreamError::Failed(why) if why.contains("took too long")));
    }

    #[test]
    fn a_callers_writer_error_keeps_its_kind() {
        struct FailingWriter {
            write_fails: bool,
        }
        impl Write for FailingWriter {
            fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
                if self.write_fails { Err(ErrorKind::PermissionDenied.into()) } else { Ok(bytes.len()) }
            }

            fn flush(&mut self) -> std::io::Result<()> {
                Err(ErrorKind::BrokenPipe.into())
            }
        }

        let _only = OnlyWorker::new();
        allow_in_process();
        let dwg = dwg();
        let limits = StreamLimits::default();
        let reply = reply(limits, &dwg);
        for (write_fails, kind) in [(true, ErrorKind::PermissionDenied), (false, ErrorKind::BrokenPipe)] {
            let mut out = FailingWriter { write_fails };
            for result in [relayed(&reply, limits.max_dxf_bytes, &mut out, go_on), decode_to(Cursor::new(&dwg), limits, &mut out, go_on)] {
                assert!(matches!(&result, Err(StreamError::Io(e)) if e.kind() == kind), "{result:?}");
            }
        }
    }

    #[test]
    fn a_read_is_refused_without_a_worker() {
        let _only = OnlyWorker::new();
        let read = || decode_to(Cursor::new(b"AC1032"), StreamLimits::default(), &mut Vec::new(), |_| ControlFlow::Continue(())).unwrap_err();
        assert_eq!(read().to_string(), NO_WORKER);
        allow_in_process();
        use_worker("/nonexistent/craft-dwg-worker".into(), Vec::new());
        assert!(read().to_string().contains("could not start"));
    }

    /// A file that says it is longer than what it gives.
    struct Shorter(Cursor<Vec<u8>>);

    impl Read for Shorter {
        fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
            self.0.read(out)
        }
    }

    impl Seek for Shorter {
        fn seek(&mut self, to: SeekFrom) -> std::io::Result<u64> {
            Ok(self.0.seek(to)? + if matches!(to, SeekFrom::End(_)) { 1 } else { 0 })
        }
    }

    #[test]
    fn a_file_that_became_shorter_is_an_error() {
        let _only = OnlyWorker::new();
        allow_in_process();
        let read = || match decode_to(Shorter(Cursor::new(dwg())), StreamLimits::default(), &mut Vec::new(), go_on) {
            Err(StreamError::Io(e)) => e.kind(),
            other => panic!("{other:?}"),
        };
        assert_eq!(read(), std::io::ErrorKind::UnexpectedEof);
        #[cfg(unix)]
        {
            use_worker("sh".into(), vec!["-c".into(), SHELL_REPLY.into()]);
            assert_eq!(read(), std::io::ErrorKind::UnexpectedEof);
        }
    }

    #[cfg(unix)]
    const SHELL_REPLY: &str = "cat > /dev/null; printf '\\002\\002\\000\\000\\000hi\\000\\000\\000\\000\\000'";

    /// A whole reply counts only when the worker then exits without an error, as for `decode`.
    #[cfg(unix)]
    #[test]
    fn a_worker_that_exits_with_an_error_has_failed() {
        let _only = OnlyWorker::new();
        let read = |exit: &str| {
            let script = format!("{SHELL_REPLY}; exit {exit}");
            use_worker("sh".into(), vec!["-c".into(), script.into()]);
            let mut out = Vec::new();
            decode_to(Cursor::new(b"AC1032"), StreamLimits::default(), &mut out, go_on).map(|notes| (out, notes))
        };
        assert_eq!(read("0").unwrap(), (b"hi".to_vec(), Vec::new()));
        assert!(matches!(read("3"), Err(StreamError::Failed(why)) if why.contains("the DWG worker stopped")));
    }

    /// A process that the worker started and that outlives it can hold its standard error open: a
    /// read does not wait for that.
    #[cfg(unix)]
    #[test]
    fn a_read_does_not_wait_for_what_the_worker_started() {
        let _only = OnlyWorker::new();
        // The reply's 10 bytes of DXF are the process number.
        let script = "sleep 120 <&- >&- & cat > /dev/null; printf '\\002\\012\\000\\000\\000%010d\\000\\000\\000\\000\\000' $!";
        use_worker("sh".into(), vec!["-c".into(), script.into()]);
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut out = Vec::new();
            let result = decode_to(Cursor::new(b"AC1032"), StreamLimits::default(), &mut out, go_on);
            let _ = tx.send(result.map(|_| out));
        });
        // The deadline only keeps a read that waits from holding the test up.
        let out = rx.recv_timeout(Duration::from_secs(60)).expect("the read waited").unwrap();
        let started: u32 = String::from_utf8(out).unwrap().trim_start_matches('0').parse().unwrap();
        assert!(std::process::Command::new("kill").arg(started.to_string()).status().unwrap().success(), "it had ended before the read");
    }

    #[cfg(unix)]
    #[test]
    fn refusing_any_pipe_thread_stops_the_worker() {
        let _only = OnlyWorker::new();
        use_worker("sh".into(), vec!["-c".into(), "exec sleep 120".into()]);
        for allowed in [0, 1, 2] {
            let (tx, rx) = std::sync::mpsc::channel();
            std::thread::spawn(move || {
                thread_refusal::after(allowed);
                // More than a pipe holds, so the writer can block if it starts.
                let source = Cursor::new(vec![0; 1 << 20]);
                let result = decode_to(source, StreamLimits::default(), &mut Vec::new(), go_on);
                let _ = tx.send(result);
            });
            let result = rx.recv_timeout(Duration::from_secs(60)).expect("the worker was not stopped");
            assert!(
                matches!(&result, Err(StreamError::Failed(why)) if why.contains("could not start (thread refused by the test)")),
                "{allowed} threads allowed: {result:?}"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_read_can_be_canceled_after_the_reply_while_the_worker_is_alive() {
        use std::cell::Cell;

        struct FlushSignal<'a>(&'a Cell<bool>);
        impl Write for FlushSignal<'_> {
            fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
                Ok(bytes.len())
            }

            fn flush(&mut self) -> std::io::Result<()> {
                self.0.set(true);
                Ok(())
            }
        }

        let _only = OnlyWorker::new();
        let script = format!("{SHELL_REPLY}; exec 1>&-; exec sleep 120");
        use_worker("sh".into(), vec!["-c".into(), script.into()]);
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let flushed = Cell::new(false);
            let result = decode_to(Cursor::new(b"AC1032"), StreamLimits::default(), &mut FlushSignal(&flushed), |_| {
                if flushed.get() { ControlFlow::Break(()) } else { ControlFlow::Continue(()) }
            });
            let _ = tx.send(result);
        });
        let result = rx.recv_timeout(Duration::from_secs(60)).expect("the worker was not stopped");
        assert!(matches!(result, Err(StreamError::Canceled)), "{result:?}");
    }

    #[cfg(unix)]
    #[test]
    fn a_broken_reply_stops_a_worker_that_stays_alive() {
        let _only = OnlyWorker::new();
        let script = "cat > /dev/null; printf '\\002'; exec 1>&-; exec sleep 120";
        use_worker("sh".into(), vec!["-c".into(), script.into()]);
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let result = decode_to(Cursor::new(b"AC1032"), StreamLimits::default(), &mut Vec::new(), go_on);
            let _ = tx.send(result);
        });
        let result = rx.recv_timeout(Duration::from_secs(60)).expect("the worker was not stopped");
        assert!(matches!(&result, Err(e) if is_stopped(e)), "{result:?}");
    }

    /// A worker that never answers is stopped when the read is canceled, when the source fails, and
    /// when `watch` panics.
    #[cfg(unix)]
    #[test]
    fn a_worker_that_does_not_answer_is_stopped() {
        struct Broken(Cursor<Vec<u8>>);
        impl Read for Broken {
            fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
                Err(std::io::ErrorKind::PermissionDenied.into())
            }
        }
        impl Seek for Broken {
            fn seek(&mut self, to: SeekFrom) -> std::io::Result<u64> {
                self.0.seek(to)
            }
        }
        let _only = OnlyWorker::new();
        use_worker("sleep".into(), vec!["120".into()]);
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            // More than a pipe holds, so the request is still being written.
            let file = || Cursor::new(vec![0; 1 << 20]);
            let mut asked = 0;
            let canceled = decode_to(file(), StreamLimits::default(), &mut Vec::new(), |_| {
                asked += 1;
                if asked > 2 { ControlFlow::Break(()) } else { ControlFlow::Continue(()) }
            });
            let unread = decode_to(Broken(file()), StreamLimits::default(), &mut Vec::new(), |_| ControlFlow::Continue(()));
            let panicked = std::panic::catch_unwind(|| {
                let mut asked = 0;
                decode_to(file(), StreamLimits::default(), &mut Vec::new(), |_| {
                    asked += 1;
                    assert!(asked < 3, "the caller fails");
                    ControlFlow::Continue(())
                })
            });
            let _ = tx.send((canceled, unread, panicked.is_err()));
        });
        // The deadline only keeps a worker that is never stopped from holding the test up.
        let (canceled, unread, panicked) = rx.recv_timeout(Duration::from_secs(60)).expect("the worker was not stopped");
        assert!(matches!(canceled, Err(StreamError::Canceled)), "{canceled:?}");
        assert!(matches!(&unread, Err(StreamError::Io(e)) if e.kind() == std::io::ErrorKind::PermissionDenied), "{unread:?}");
        assert!(panicked);
    }
}
