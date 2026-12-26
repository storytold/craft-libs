//! Loopback TCP ports that a test can close and open again.
//!
//! A test that binds port 0, closes the listener and uses the number later races with every other
//! program on the machine: the system can give the number to another listener or to an outgoing
//! connection meanwhile. [`ReservedPort`] holds a number for one test instead:
//!
//! * The number comes from 20000 to 26999, below the ports that Linux (from 32768), macOS and
//!   Windows (from 49152) hand out by default, so no bind of port 0 and no outgoing connection gets
//!   it. A machine set up to hand out ports from this range loses that protection.
//! * Each reservation holds the UDP port of the same number, and a number whose UDP port is taken is
//!   skipped, so tests in other threads and processes that reserve a port get another one. The TCP
//!   port stays free for the test. The system releases the UDP port when the process ends.
//!
//! A number is skipped too when its TCP port can't be bound on 127.0.0.1, or when a program answers
//! there: macOS and Windows allow that bind beside a listener on 0.0.0.0. A program that binds a
//! fixed port in the range during the test is not kept out.

use std::io::{self, ErrorKind};
use std::net::{Ipv4Addr, TcpListener, TcpStream, UdpSocket};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

/// The lowest port reserved.
const FIRST: u16 = 20_000;

/// How many ports the range holds.
const COUNT: u16 = 7_000;

/// How far apart the first tries of two processes with consecutive ids are, so test processes that
/// start together rarely try the same numbers.
const STRIDE: u32 = 61;

/// How long a connection to a port may take to be accepted. The system accepts one on loopback at
/// once, also for a busy program; Windows needs about two seconds to refuse one, so the wait is cut
/// short there.
const ANSWER_TIME: Duration = Duration::from_millis(100);

/// A TCP port on 127.0.0.1 that no other reservation has while this value lives, and that the system
/// gives to no other program by itself.
///
/// Nothing listens on it until the test does. Declare it before the servers that use it, so it is
/// dropped after them.
#[derive(Debug)]
pub struct ReservedPort {
    port: u16,
    /// The UDP port of the same number, which marks the TCP port as taken.
    _mark: UdpSocket,
}

impl ReservedPort {
    /// Reserves a port that nothing listens on.
    ///
    /// # Errors
    ///
    /// `AddrInUse` when every port of the range is taken, or the first error of a bind that failed
    /// for another reason than the port being taken or withheld by the system.
    pub fn new() -> io::Result<Self> {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let first = std::process::id().wrapping_mul(STRIDE).wrapping_add(NEXT.fetch_add(1, Ordering::Relaxed));
        // The remainder is below `COUNT`, so it fits.
        Self::from_offset((first % u32::from(COUNT)) as u16)
    }

    /// Reserves the first usable port at or after `offset` into the range, going round once.
    fn from_offset(offset: u16) -> io::Result<Self> {
        for step in 0..COUNT {
            let port = nth_port(offset, step);
            let Some(mark) = usable(UdpSocket::bind((Ipv4Addr::LOCALHOST, port)))? else { continue };
            if usable(TcpListener::bind((Ipv4Addr::LOCALHOST, port)))?.is_some() && !answers(port) {
                return Ok(Self { port, _mark: mark });
            }
        }
        Err(io::Error::new(ErrorKind::AddrInUse, format!("every port from {FIRST} to {} is taken", FIRST + COUNT - 1)))
    }

    /// The port's number.
    #[must_use]
    pub fn port(&self) -> u16 {
        self.port
    }

    /// Listens on the port, on 127.0.0.1. After the listener is dropped the port can be listened on
    /// again.
    ///
    /// # Errors
    ///
    /// The bind's error, such as `AddrInUse` while the test already listens on the port.
    pub fn listen(&self) -> io::Result<TcpListener> {
        TcpListener::bind((Ipv4Addr::LOCALHOST, self.port))
    }
}

/// The port `step` places after `offset` in the range, going round from its last port to its first.
fn nth_port(offset: u16, step: u16) -> u16 {
    FIRST + (offset + step) % COUNT
}

/// Whether something accepts a connection to `port` on 127.0.0.1.
fn answers(port: u16) -> bool {
    TcpStream::connect_timeout(&(Ipv4Addr::LOCALHOST, port).into(), ANSWER_TIME).is_ok()
}

/// The socket of a bind; `None` when the port is taken, or withheld by the system (Windows answers
/// `PermissionDenied` for a port in an excluded range or one another program holds exclusively).
fn usable<T>(bound: io::Result<T>) -> io::Result<Option<T>> {
    match bound {
        Ok(socket) => Ok(Some(socket)),
        Err(e) if matches!(e.kind(), ErrorKind::AddrInUse | ErrorKind::PermissionDenied) => Ok(None),
        Err(e) => Err(e),
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    /// A reservation that starts its search at `port`.
    fn from_port(port: u16) -> ReservedPort {
        ReservedPort::from_offset(port - FIRST).unwrap()
    }

    /// While a port is reserved, a search that starts at it goes on to another one, although nothing
    /// listens on it.
    #[test]
    fn a_reserved_port_is_given_out_once() {
        let first = ReservedPort::new().unwrap();
        let second = from_port(first.port());
        assert_ne!(second.port(), first.port());
    }

    /// A port with a listener is skipped, although no reservation holds it.
    #[test]
    fn a_port_something_listens_on_is_skipped() {
        let reserved = ReservedPort::new().unwrap();
        let port = reserved.port();
        let _listener = reserved.listen().unwrap();
        drop(reserved);
        assert_ne!(from_port(port).port(), port);
    }

    /// The same for a listener on every address.
    #[test]
    fn a_port_something_listens_on_at_every_address_is_skipped() {
        let reserved = ReservedPort::new().unwrap();
        let port = reserved.port();
        let _listener = TcpListener::bind((Ipv4Addr::UNSPECIFIED, port)).unwrap();
        drop(reserved);
        assert_ne!(from_port(port).port(), port);
    }

    /// A search from the last port of the range goes on at the first one.
    #[test]
    fn the_search_goes_round_the_range() {
        assert_eq!(nth_port(COUNT - 1, 0), FIRST + COUNT - 1);
        assert_eq!(nth_port(COUNT - 1, 1), FIRST);
    }

    /// The test can listen, stop and listen again; a second listener meanwhile is refused.
    #[test]
    fn a_reserved_port_can_be_listened_on_again() {
        let reserved = ReservedPort::new().unwrap();
        let listener = reserved.listen().unwrap();
        assert_eq!(listener.local_addr().unwrap().port(), reserved.port());
        assert_eq!(reserved.listen().unwrap_err().kind(), ErrorKind::AddrInUse);
        drop(listener);
        reserved.listen().unwrap();
    }

    /// Only a taken or withheld port is skipped; another failure ends the search.
    #[test]
    fn a_bind_that_fails_for_another_reason_is_an_error() {
        for skipped in [ErrorKind::AddrInUse, ErrorKind::PermissionDenied] {
            assert!(usable::<()>(Err(skipped.into())).unwrap().is_none(), "{skipped}");
        }
        assert_eq!(usable::<()>(Err(ErrorKind::AddrNotAvailable.into())).unwrap_err().kind(), ErrorKind::AddrNotAvailable);
    }
}
