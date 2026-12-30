//! Receive the native SpaceNav event stream without claiming an input device.
//! See <https://spacenav.sourceforge.net/man_libspnav/> and the frame description at
//! <https://docs.rs/spnav-rs/0.1.1/spnav_rs/protocol/index.html>. The native socket works
//! independently of X11. Only motion and button events are needed, with no configuration writes.

pub use super::report::Report;

use rustix::io::Errno;
use rustix::net::{AddressFamily, SocketAddrUnix, SocketFlags, SocketType, connect, socket_with};
use std::io::{self, ErrorKind, Read};
use std::os::unix::net::UnixStream;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

const SOCKET: &str = "/run/spnav.sock";
const CONNECT_TIMEOUT: Duration = Duration::from_millis(100);
const READ_TIMEOUT: Duration = Duration::from_millis(100);
const RECONNECT: Duration = Duration::from_secs(1);
const FRAME_BYTES: usize = size_of::<[i32; 8]>();

/// One connection to the system daemon. There is no event queue on the UI thread.
pub(super) struct Client {
    stop: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

impl Client {
    pub(super) fn open_with_buttons(
        _signature: [u8; 4],
        _app: &str,
        mask: u32,
        receive: impl Fn(Report) + Send + 'static,
    ) -> io::Result<Option<Self>> {
        let address = SocketAddrUnix::new(SOCKET)?;
        let stop = Arc::new(AtomicBool::new(false));
        let mut stream = match connect_daemon(&address, &stop) {
            Ok(stream) => stream,
            Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::ConnectionRefused) => return Ok(None),
            Err(e) => return Err(e),
        };
        let done = stop.clone();
        let worker = thread::Builder::new().name("craft-spacenav".into()).spawn(move || {
            while !done.load(Ordering::Relaxed) {
                listen(&mut stream, mask, &done, &receive);
                if done.load(Ordering::Relaxed) {
                    return;
                }
                receive(Report::Device { connected: false });
                while !done.load(Ordering::Relaxed) {
                    thread::park_timeout(RECONNECT);
                    if done.load(Ordering::Relaxed) {
                        return;
                    }
                    if let Ok(new) = connect_daemon(&address, &done) {
                        stream = new;
                        break;
                    }
                }
            }
        })?;
        Ok(Some(Self { stop, worker: Some(worker) }))
    }

    // The event stream has no product ID. Do not assume that a running daemon has hardware
    pub(super) fn device(&self) -> u32 {
        0
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(worker) = self.worker.take() {
            worker.thread().unpark();
            let _ = worker.join();
        }
    }
}

// A full Linux Unix socket listen queue returns EAGAIN in nonblocking mode.
// Retry with a fresh socket for a short, interruptible interval on startup and reconnect.
fn connect_daemon(address: &SocketAddrUnix, stop: &AtomicBool) -> io::Result<UnixStream> {
    let deadline = Instant::now() + CONNECT_TIMEOUT;
    loop {
        if stop.load(Ordering::Relaxed) {
            return Err(ErrorKind::Interrupted.into());
        }
        let fd = socket_with(AddressFamily::UNIX, SocketType::STREAM, SocketFlags::NONBLOCK | SocketFlags::CLOEXEC, None)?;
        match connect(&fd, address) {
            Ok(()) => {
                let stream = UnixStream::from(fd);
                stream.set_nonblocking(false)?;
                stream.set_read_timeout(Some(READ_TIMEOUT))?;
                return Ok(stream);
            }
            Err(Errno::AGAIN) => {
                let remaining = deadline.saturating_duration_since(Instant::now());
                if remaining.is_zero() {
                    return Err(ErrorKind::TimedOut.into());
                }
                thread::park_timeout(remaining.min(Duration::from_millis(10)));
            }
            Err(e) => return Err(e.into()),
        }
    }
}

fn listen(stream: &mut impl Read, mask: u32, stop: &AtomicBool, receive: &impl Fn(Report)) {
    let mut frame = [0; FRAME_BYTES];
    let mut filled = 0;
    let mut held = 0;
    let mut connected = false;
    while !stop.load(Ordering::Relaxed) {
        // A read timeout can split a frame. Retain the bytes already received
        match stream.read(&mut frame[filled..]) {
            Ok(0) => return,
            Ok(n) => filled += n,
            Err(e) if matches!(e.kind(), ErrorKind::Interrupted | ErrorKind::WouldBlock | ErrorKind::TimedOut) => continue,
            Err(_) => return,
        }
        if filled == frame.len() {
            filled = 0;
            if let Some(report) = decode(frame, mask, &mut held) {
                if !connected {
                    receive(Report::Device { connected: true });
                    connected = true;
                }
                receive(report);
            }
        }
    }
}

fn decode(frame: [u8; FRAME_BYTES], mask: u32, held: &mut u32) -> Option<Report> {
    const MOTION: i32 = 0;
    const DOWN: i32 = 1;
    const UP: i32 = 2;
    let mut words = [0; 8];
    for (word, bytes) in words.iter_mut().zip(frame.as_chunks::<4>().0) {
        *word = i32::from_ne_bytes(*bytes);
    }
    match words {
        [MOTION, x, y, z, rx, ry, rz, _period] => {
            // SpaceNav uses X right, Y up and negative Z toward the user. Measure time
            // once in Input, including the final zero report, as on the other platforms
            const FULL: i32 = 500;
            let scaled = [x, z.saturating_neg(), y.saturating_neg(), rx, rz.saturating_neg(), ry.saturating_neg()]
                .map(|v| (f64::from(v.clamp(-FULL, FULL)) * super::FULL_SCALE / f64::from(FULL)).round() as i16);
            Some(Report::Axes(scaled))
        }
        [kind @ (DOWN | UP), index, ..] => {
            let bit = 1_u32.checked_shl(u32::try_from(index).ok()?)? & mask;
            let next = if kind == DOWN { *held | bit } else { *held & !bit };
            if *held == next {
                return None;
            }
            *held = next;
            Some(Report::Buttons(next))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests;
