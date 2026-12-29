//! Reads of the pipe a clipboard owner sends its data on, with a time and a size limit. They need no Wayland library, so
//! the BSDs build them too.

use std::os::fd::{AsFd, BorrowedFd};
use std::time::{Duration, Instant};

use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::fs::{OFlags, fcntl_getfl, fcntl_setfl};
use rustix::io::Errno;

/// Chunk size for non-blocking pipe reads.
const READ_CHUNK: usize = 64 * 1024;
/// Poll interval while transfers or syncs are active.
pub(crate) const ACTIVE_POLL: Timespec = Timespec { tv_sec: 0, tv_nsec: 20_000_000 };
/// Idle stall deadline when a peer stops sending on an offer pipe.
pub const READ_STALL_TIMEOUT: Duration = Duration::from_secs(2);

/// Why reading a MIME payload from the Wayland clipboard failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReadError {
    /// The payload exceeded the caller's byte limit.
    TooLarge,
    /// The read's deadline passed, or the owner stopped sending, before the whole payload arrived. [`read_pipe`] gives
    /// `Ok(None)` for it.
    TimedOut,
    /// Protocol, pipe, or worker failure.
    Failed(String),
}

impl std::fmt::Display for ReadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::TooLarge => f.write_str("the clipboard payload exceeded the size limit"),
            Self::TimedOut => f.write_str("the clipboard payload did not arrive in time"),
            Self::Failed(reason) => f.write_str(reason),
        }
    }
}

impl std::error::Error for ReadError {}

/// The bytes `pipe`'s writer sends until it closes the pipe, at most `limit` of them; `Ok(None)` when the writer sends
/// nothing for `stall` or has not closed the pipe by `end`. The clipboard's own reads use [`READ_STALL_TIMEOUT`].
/// `pipe` is made non-blocking.
pub fn read_pipe(pipe: impl AsFd, limit: u64, end: Instant, stall: Duration) -> Result<Option<Vec<u8>>, ReadError> {
    let fd = pipe.as_fd();
    let flags = fcntl_getfl(fd).map_err(|e| ReadError::Failed(e.to_string()))?;
    fcntl_setfl(fd, flags | OFlags::NONBLOCK).map_err(|e| ReadError::Failed(e.to_string()))?;
    read_until_end(fd, limit, end, stall, || {
        let mut fds = [PollFd::new(&fd, PollFlags::IN)];
        match poll(&mut fds, Some(&ACTIVE_POLL)) {
            Ok(_) | Err(Errno::INTR) => Ok(()),
            Err(e) => Err(ReadError::Failed(format!("pipe poll failed: {e}"))),
        }
    })
}

/// [`read_pipe`]'s loop over the non-blocking `fd`, with `wait` run between reads until `fd` may have more to read.
pub(crate) fn read_until_end(
    fd: BorrowedFd<'_>,
    limit: u64,
    end: Instant,
    stall: Duration,
    mut wait: impl FnMut() -> Result<(), ReadError>,
) -> Result<Option<Vec<u8>>, ReadError> {
    let mut stall_deadline = Instant::now() + stall;
    let mut out = Vec::new();
    let mut buf = [0u8; READ_CHUNK];
    loop {
        let now = Instant::now();
        if now >= end || now >= stall_deadline {
            return Ok(None);
        }
        match read_pipe_available(fd, &mut out, &mut buf, limit, end)? {
            PipeRead::Done => return Ok(Some(out)),
            PipeRead::TimedOut => return Ok(None),
            PipeRead::Progress => stall_deadline = Instant::now() + stall,
            PipeRead::WouldBlock => {}
        }
        wait()?;
    }
}

enum PipeRead {
    Done,
    TimedOut,
    Progress,
    WouldBlock,
}

fn read_pipe_available(fd: BorrowedFd<'_>, out: &mut Vec<u8>, buf: &mut [u8; READ_CHUNK], limit: u64, end: Instant) -> Result<PipeRead, ReadError> {
    let mut progressed = false;
    loop {
        if Instant::now() >= end {
            return Ok(PipeRead::TimedOut);
        }
        let remaining = limit.saturating_sub(out.len() as u64);
        let max_read = remaining.saturating_add(1).min(buf.len() as u64) as usize;
        match rustix::io::read(fd, &mut buf[..max_read]) {
            Ok(0) => return Ok(if Instant::now() < end { PipeRead::Done } else { PipeRead::TimedOut }),
            Ok(n) => {
                progressed = true;
                out.extend_from_slice(&buf[..n]);
                if out.len() as u64 > limit {
                    return Err(ReadError::TooLarge);
                }
            }
            Err(Errno::AGAIN) => return Ok(if progressed { PipeRead::Progress } else { PipeRead::WouldBlock }),
            Err(Errno::INTR) => continue,
            Err(e) => return Err(ReadError::Failed(format!("pipe read failed: {e}"))),
        }
    }
}
