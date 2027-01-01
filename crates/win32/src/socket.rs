//! Ending the reads and writes that wait on a socket (`CancelIoEx`), for `craft-control-protocol`'s connections.

use std::os::windows::io::{AsRawSocket, AsSocket};
use std::ptr::null;

use windows_sys::Win32::Foundation::HANDLE;
use windows_sys::Win32::System::IO::CancelIoEx;

/// Cancels the reads and writes that wait on `socket`, on any thread and through any handle to it. Returns whether
/// there was one to cancel.
///
/// Shut the socket down first. A blocking read or write whose wait is canceled fails with `WSAEINTR` on some versions
/// of Windows. On others it tries again: it then fails on a socket that is shut down, and waits again on an open one,
/// up to its time limit. `shutdown` alone does not end a wait that has begun.
pub fn cancel_io(socket: &impl AsSocket) -> bool {
    let socket = socket.as_socket();
    // SAFETY: `socket` borrows an open socket, so the handle is valid during the call. A null `OVERLAPPED` names every
    // request of this process on it, and none is read or freed here: each stays with the call that waits for its end.
    unsafe { CancelIoEx(socket.as_raw_socket() as HANDLE, null()) != 0 }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{ErrorKind, Read};
    use std::net::{Shutdown, TcpListener, TcpStream};
    use std::time::Duration;

    #[test]
    #[expect(clippy::disallowed_methods, reason = "the test cancels through a second handle")]
    fn a_read_that_waits_ends_when_its_socket_is_shut_down_and_canceled() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let _silent = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let mut reads = listener.accept().unwrap().0;
        // Only stops a hung test.
        reads.set_read_timeout(Some(Duration::from_secs(60))).unwrap();
        let other = reads.try_clone().unwrap();
        assert!(!cancel_io(&other), "nothing waits yet");
        let read = std::thread::spawn(move || reads.read(&mut [0; 1]));
        while !cancel_io(&other) {
            assert!(!read.is_finished(), "the read waits for input");
            std::thread::yield_now();
        }
        other.shutdown(Shutdown::Both).unwrap();
        cancel_io(&other);
        // It ends with no bytes or with an error, by the version of Windows, but not at its time limit.
        match read.join().unwrap() {
            Ok(read) => assert_eq!(read, 0),
            Err(error) => assert!(!matches!(error.kind(), ErrorKind::TimedOut | ErrorKind::WouldBlock), "{error:?}"),
        }
    }
}
