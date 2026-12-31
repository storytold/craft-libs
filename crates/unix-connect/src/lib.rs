//! A connection to a Unix socket that ends at a time limit: [`connect_unix`].
//!
//! The crate is empty on systems without Unix sockets.

#![cfg(unix)]
#![warn(missing_docs)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

use std::io::{self, ErrorKind};
use std::os::fd::OwnedFd;
use std::os::unix::ffi::OsStrExt as _;
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::time::{Duration, Instant};

use socket2::{Domain, SockAddr, Socket, Type};

/// The pause between two tries while the server's queue is full.
const PAUSE: Duration = Duration::from_millis(5);

/// Connects to the socket at `path`. The stream blocks, like the one returned by `UnixStream::connect`.
///
/// The first attempt runs even when `limit` is zero. Retries run only while time remains.
/// `UnixStream::connect` waits on Linux with no limit while the server's queue is full. Here that ends with
/// [`ErrorKind::TimedOut`]. A path with a NUL character is [`ErrorKind::InvalidInput`]: on Linux, one that starts with NUL
/// is a name outside the file system.
pub fn connect_unix(path: impl AsRef<Path>, limit: Duration) -> io::Result<UnixStream> {
    let path = path.as_ref();
    if path.as_os_str().as_bytes().contains(&0) {
        return Err(io::Error::new(ErrorKind::InvalidInput, "the socket path contains a NUL character"));
    }
    let address = SockAddr::unix(path)?;
    let socket = connect_within(limit, || {
        let socket = Socket::new(Domain::UNIX, Type::STREAM, None)?;
        socket.set_nonblocking(true)?;
        socket.connect(&address)?;
        Ok(socket)
    })?;
    socket.set_nonblocking(false)?;
    Ok(UnixStream::from(OwnedFd::from(socket)))
}

fn connect_within<T>(limit: Duration, connect: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    let started = Instant::now();
    retry(connect, || limit.saturating_sub(started.elapsed()), std::thread::sleep)
}

/// Calls `connect` until it gives something else than [`ErrorKind::WouldBlock`], which means that the server's queue is
/// full, or until `remaining` is zero. It sleeps between the calls.
fn retry<T>(mut connect: impl FnMut() -> io::Result<T>, mut remaining: impl FnMut() -> Duration, mut sleep: impl FnMut(Duration)) -> io::Result<T> {
    loop {
        match connect() {
            Err(error) if error.kind() == ErrorKind::WouldBlock => {}
            result => return result,
        }
        let left = remaining();
        if !left.is_zero() {
            sleep(PAUSE.min(left));
            if !remaining().is_zero() {
                continue;
            }
        }
        return Err(io::Error::new(ErrorKind::TimedOut, "the server's queue of connections is full"));
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "tests")]

    use std::io::{Read as _, Write as _};
    use std::os::unix::net::UnixListener;

    use super::*;

    const LONG: Duration = Duration::from_secs(3600);

    #[test]
    fn a_connect_is_tried_again_while_the_queue_is_full_and_until_the_limit() {
        let mut tries = 0;
        let connected = retry(
            || {
                tries += 1;
                if tries < 3 { Err(ErrorKind::WouldBlock.into()) } else { Ok(tries) }
            },
            || LONG,
            |_| {},
        );
        assert_eq!(connected.unwrap(), 3);
        assert_eq!(connect_within(Duration::ZERO, || Ok(1)).unwrap(), 1);
        let full = connect_within(Duration::ZERO, || Err::<(), _>(ErrorKind::WouldBlock.into()));
        assert_eq!(full.unwrap_err().kind(), ErrorKind::TimedOut);

        let mut tries = 0;
        let refused = connect_within(LONG, || {
            tries += 1;
            Err::<(), _>(ErrorKind::ConnectionRefused.into())
        });
        assert_eq!((refused.unwrap_err().kind(), tries), (ErrorKind::ConnectionRefused, 1), "only a full queue is worth another try");
    }

    #[test]
    fn a_retry_is_skipped_when_the_sleep_uses_up_the_limit() {
        let left = std::cell::Cell::new(PAUSE);
        let mut tries = 0;
        let result = retry(
            || {
                tries += 1;
                if tries == 1 { Err(ErrorKind::WouldBlock.into()) } else { Ok(()) }
            },
            || left.get(),
            |pause| left.set(left.get() - pause),
        );
        assert_eq!((result.unwrap_err().kind(), tries), (ErrorKind::TimedOut, 1));
    }

    #[test]
    fn a_connection_carries_bytes_and_blocks() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("s");
        let listener = UnixListener::bind(&path).unwrap();
        let mut stream = connect_unix(&path, LONG).unwrap();
        let (mut peer, _) = listener.accept().unwrap();
        peer.write_all(b"hi").unwrap();
        drop(peer);
        let mut text = String::new();
        stream.read_to_string(&mut text).unwrap();
        assert_eq!(text, "hi");

        // A read waits for its time limit when nothing comes. One of a nonblocking socket fails at once.
        let mut idle = connect_unix(&path, LONG).unwrap();
        let (_peer, _) = listener.accept().unwrap();
        idle.set_read_timeout(Some(Duration::from_millis(40))).unwrap();
        let started = Instant::now();
        let error = idle.read(&mut [0]).unwrap_err();
        assert!(matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut), "{error}");
        assert!(started.elapsed() >= Duration::from_millis(20));
    }

    #[test]
    fn a_path_with_a_nul_character_or_without_a_socket_is_refused() {
        for path in ["\0name", "/tmp/a\0b"] {
            assert_eq!(connect_unix(path, LONG).unwrap_err().kind(), ErrorKind::InvalidInput, "{path:?}");
        }
        let folder = tempfile::tempdir().unwrap();
        assert_eq!(connect_unix(folder.path().join("none"), LONG).unwrap_err().kind(), ErrorKind::NotFound);
    }

    // Other systems refuse a connection to a full queue at once.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_connect_to_a_full_queue_ends_with_the_limit() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("full");
        let listener = Socket::new(Domain::UNIX, Type::STREAM, None).unwrap();
        listener.bind(&SockAddr::unix(&path).unwrap()).unwrap();
        // The queue has room for one connection.
        listener.listen(0).unwrap();
        let _first = connect_unix(&path, LONG).unwrap();
        let second = connect_unix(&path, Duration::from_millis(20));
        assert_eq!(second.unwrap_err().kind(), ErrorKind::TimedOut);
        let _accepted = listener.accept().unwrap();
        assert!(connect_unix(&path, LONG).is_ok(), "there is room again");
    }
}
