//! The test of a local server whose clients sign in with a token: connections that never sign in do
//! not keep a client with the token out.
//!
//! [`fill_waiting_places`] runs it against a server through three closures, so the same steps cover
//! servers with different protocols.

use std::collections::VecDeque;
use std::io::{self, ErrorKind, Read};
use std::net::TcpStream;
#[cfg(unix)]
use std::os::unix::net::UnixStream;

/// The most a silent connection may be sent before it is closed, in bytes.
const MOST_SENT: usize = 64 * 1024;

/// The client's end of a connection.
pub trait Peer: Read {
    /// Chooses whether a read returns `WouldBlock` at once when nothing has arrived.
    fn set_nonblocking(&self, nonblocking: bool) -> io::Result<()>;
}

impl Peer for TcpStream {
    fn set_nonblocking(&self, nonblocking: bool) -> io::Result<()> {
        TcpStream::set_nonblocking(self, nonblocking)
    }
}

#[cfg(unix)]
impl Peer for UnixStream {
    fn set_nonblocking(&self, nonblocking: bool) -> io::Result<()> {
        UnixStream::set_nonblocking(self, nonblocking)
    }
}

/// The silent connections of [`fill_waiting_places`].
#[derive(Debug)]
pub struct Silent<S> {
    /// What the server sent on each connection it closed for a newer one, in the order they were
    /// opened. There are as many as the server has waiting places.
    pub closed: Vec<Vec<u8>>,
    /// The connections that did not have to make place, in blocking mode, the oldest first. There
    /// is one fewer than the server has waiting places.
    pub waiting: Vec<S>,
}

/// Fills all `places` that a server has for connections that have not signed in, and checks that a
/// client with the token is served all the same. The server needs places for two signed-in clients
/// at once.
///
/// 1. A first client signs in.
/// 2. `places` connections that send nothing are opened. Then one more is opened `places - 1` times.
///    Each time the server must close the one that has waited longest, and no other.
/// 3. A second client signs in while every place is taken, which closes one more silent connection.
/// 4. The server must still answer both clients, and must not have closed the other silent connections
///    by then. One that it closes later is not noticed.
///
/// `connect` returns a connection in blocking mode and sends nothing. Give it a read timeout, which
/// only stops a hung test: a read that times out means that the server left the connection open.
/// `sign_in` connects, shows the token and returns once the server has answered. `ask` sends one more
/// request on that connection and checks its answer.
///
/// The server's own time limit for signing in must not pass during the test: set it far off or stop
/// the server's clock. The function itself never sleeps. No more than `places` connections are closed
/// in all, so a server that limits how many closed connections may still be ending refuses none.
///
/// # Panics
///
/// When `places` is 0, when the server leaves open the connection that has waited longest or closes
/// one that need not make place, when it sends one of the latter anything or any one more than
/// 64 KiB, when a connection can't be read or switched between blocking and nonblocking mode,
/// when a read reports more bytes than fit in its buffer, or when one of the closures panics.
pub fn fill_waiting_places<S: Peer, C>(
    places: usize,
    mut connect: impl FnMut() -> S,
    mut sign_in: impl FnMut() -> C,
    mut ask: impl FnMut(&mut C),
) -> Silent<S> {
    assert!(places > 0, "a server without a place for new connections lets no client sign in");
    let mut first = sign_in();
    let mut waiting: VecDeque<S> = (0..places).map(|_| connect()).collect();
    let mut closed = Vec::with_capacity(places);
    let mut close_oldest = |waiting: &mut VecDeque<S>| {
        let number = closed.len() + 1;
        if let Some(mut oldest) = waiting.pop_front() {
            let end = read_until_closed(&mut oldest);
            assert!(end.closed, "silent connection {number} has waited longest and is still open");
            closed.push(end.sent);
        }
        // Later one of these is the oldest, and then a close that came too early would pass.
        check_open(waiting);
    };
    for _ in 1..places {
        waiting.push_back(connect());
        close_oldest(&mut waiting);
    }
    let mut second = sign_in();
    close_oldest(&mut waiting);
    ask(&mut first);
    ask(&mut second);
    check_open(&mut waiting);
    Silent { closed, waiting: waiting.into() }
}

/// Fails when the server has closed one of the connections that did not have to make place, or has
/// sent it something.
fn check_open<S: Peer>(waiting: &mut VecDeque<S>) {
    for (n, connection) in waiting.iter_mut().enumerate() {
        let number = n + 1;
        let set = connection.set_nonblocking(true);
        assert!(set.is_ok(), "waiting connection {number} can't be read without waiting: {set:?}");
        let end = read_until_closed(connection);
        assert!(!end.closed, "waiting connection {number} was closed, though no newer one needed its place");
        assert!(end.sent.is_empty(), "waiting connection {number} was sent {:?}", String::from_utf8_lossy(&end.sent));
        let set = connection.set_nonblocking(false);
        assert!(set.is_ok(), "waiting connection {number} can't be read with waiting again: {set:?}");
    }
}

/// What came of reading a connection to its end.
#[derive(Debug, PartialEq)]
struct End {
    sent: Vec<u8>,
    /// `false` when a read timed out with the connection open.
    closed: bool,
}

/// Reads a connection until the server closes it or a read times out. A reset is a close too: a
/// server that closes with input unread causes one. Any other error fails the test.
fn read_until_closed(connection: &mut impl Read) -> End {
    let mut sent = Vec::new();
    let mut part = [0; 1024];
    loop {
        match connection.read(&mut part) {
            Ok(0) => return End { sent, closed: true },
            Ok(n) => {
                assert!(n <= part.len(), "a silent connection reported reading {n} bytes into a {}-byte buffer", part.len());
                sent.extend(part.iter().copied().take(n));
            }
            Err(e) => match e.kind() {
                ErrorKind::Interrupted => {}
                ErrorKind::WouldBlock | ErrorKind::TimedOut => return End { sent, closed: false },
                kind => {
                    let closed = matches!(kind, ErrorKind::ConnectionReset | ErrorKind::ConnectionAborted | ErrorKind::BrokenPipe);
                    assert!(closed, "a silent connection can't be read: {e}");
                    return End { sent, closed };
                }
            },
        }
        assert!(sent.len() <= MOST_SENT, "a silent connection was sent more than {MOST_SENT} bytes");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;

    /// What a server does with a new connection while all places are taken.
    #[derive(Clone, Copy, PartialEq)]
    enum Full {
        ClosesOldestWaiting,
        ClosesOldest,
        RefusesNew,
        ClosesEveryWaiting,
    }

    /// A server without sockets.
    struct Server {
        full: Full,
        places: usize,
        /// The open connections, the oldest first, and whether each has signed in.
        open: Vec<(usize, bool)>,
        next: usize,
    }

    #[derive(Clone)]
    struct Shared(Rc<RefCell<Server>>);

    struct Connection {
        id: usize,
        server: Shared,
        told: bool,
    }

    impl Shared {
        fn new(full: Full, places: usize) -> Self {
            Self(Rc::new(RefCell::new(Server { full, places, open: Vec::new(), next: 0 })))
        }

        fn connect(&self) -> Connection {
            let mut server = self.0.borrow_mut();
            let id = server.next;
            server.next += 1;
            let apart = matches!(server.full, Full::ClosesOldestWaiting | Full::ClosesEveryWaiting);
            let counts = |signed_in: bool| !apart || !signed_in;
            let taken = server.open.iter().filter(|(_, signed_in)| counts(*signed_in)).count();
            let oldest = server.open.iter().position(|(_, signed_in)| counts(*signed_in));
            if taken < server.places || server.full != Full::RefusesNew {
                if let Some(oldest) = oldest.filter(|_| taken >= server.places) {
                    if server.full == Full::ClosesEveryWaiting {
                        server.open.retain(|(_, signed_in)| *signed_in);
                    } else {
                        server.open.remove(oldest);
                    }
                }
                server.open.push((id, false));
            }
            Connection { id, server: self.clone(), told: false }
        }

        fn sign_in(&self) -> Connection {
            let client = self.connect();
            for (id, signed_in) in &mut self.0.borrow_mut().open {
                *signed_in |= *id == client.id;
            }
            ask(&client);
            client
        }

        fn run(&self) -> Silent<Connection> {
            let places = self.0.borrow().places;
            fill_waiting_places(places, || self.connect(), || self.sign_in(), |client| ask(client))
        }
    }

    impl Connection {
        fn is_open(&self) -> bool {
            self.server.0.borrow().open.iter().any(|(id, _)| *id == self.id)
        }
    }

    impl Read for Connection {
        fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
            if self.is_open() {
                return Err(ErrorKind::WouldBlock.into());
            }
            if std::mem::replace(&mut self.told, true) {
                return Err(ErrorKind::ConnectionReset.into());
            }
            out[..4].copy_from_slice(b"full");
            Ok(4)
        }
    }

    impl Peer for Connection {
        // A read of this connection never waits.
        fn set_nonblocking(&self, _: bool) -> io::Result<()> {
            Ok(())
        }
    }

    fn ask(client: &Connection) {
        assert!(client.is_open(), "the client with the token was closed");
    }

    #[test]
    fn a_server_that_closes_the_one_that_waited_longest_passes() {
        for places in [1, 2, 5] {
            let silent = Shared::new(Full::ClosesOldestWaiting, places).run();
            assert_eq!(silent.closed, vec![b"full".to_vec(); places]);
            // Connection 0 is the first client, and the second one came after every silent connection.
            let waiting: Vec<usize> = silent.waiting.iter().map(|connection| connection.id).collect();
            assert_eq!(waiting, (places + 1..places * 2).collect::<Vec<_>>());
            assert!(silent.waiting.iter().all(Connection::is_open));
        }
    }

    #[test]
    #[should_panic(expected = "silent connection 1 has waited longest and is still open")]
    fn a_server_that_refuses_new_connections_fails() {
        Shared::new(Full::RefusesNew, 3).run();
    }

    #[test]
    #[should_panic(expected = "the client with the token was closed")]
    fn a_server_that_closes_a_signed_in_client_fails() {
        Shared::new(Full::ClosesOldest, 3).run();
    }

    // With two places the last silent connection stays open, so only a check after each new one finds the early close.
    #[test]
    #[should_panic(expected = "waiting connection 1 was closed")]
    fn a_server_that_closes_every_waiting_connection_for_a_new_one_fails() {
        Shared::new(Full::ClosesEveryWaiting, 2).run();
    }

    #[test]
    #[should_panic(expected = "waiting connection 1 was closed")]
    fn a_server_that_closes_every_waiting_connection_for_a_client_fails() {
        let server = Shared::new(Full::ClosesOldestWaiting, 3);
        let ask_and_clear = |client: &mut Connection| {
            ask(client);
            server.0.borrow_mut().open.retain(|(_, signed_in)| *signed_in);
        };
        fill_waiting_places(3, || server.connect(), || server.sign_in(), ask_and_clear);
    }

    #[test]
    fn a_tcp_connection_is_open_until_its_server_closes_it() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        // Only stops a hung test.
        client.set_read_timeout(Some(std::time::Duration::from_secs(20))).unwrap();
        let (mut server, _) = listener.accept().unwrap();
        let mut waiting = VecDeque::from([client]);
        check_open(&mut waiting);
        io::Write::write_all(&mut server, b"full").unwrap();
        drop(server);
        // The read waits for the close, so the connection is in blocking mode again.
        assert_eq!(read_until_closed(&mut waiting[0]), End { sent: b"full".to_vec(), closed: true });
    }

    /// A connection whose reads give these results, and the end of the stream after them.
    struct Script {
        reads: VecDeque<Result<&'static [u8], ErrorKind>>,
        nonblocking: Cell<bool>,
        fail_mode: Option<bool>,
    }

    impl Script {
        fn new(reads: &[Result<&'static [u8], ErrorKind>]) -> Self {
            Self { reads: reads.iter().copied().collect(), nonblocking: Cell::new(false), fail_mode: None }
        }
    }

    impl Read for Script {
        fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
            let sent = self.reads.pop_front().unwrap_or(Ok(b""))?;
            out[..sent.len()].copy_from_slice(sent);
            Ok(sent.len())
        }
    }

    impl Peer for Script {
        fn set_nonblocking(&self, nonblocking: bool) -> io::Result<()> {
            if self.fail_mode == Some(nonblocking) {
                return Err(ErrorKind::PermissionDenied.into());
            }
            self.nonblocking.set(nonblocking);
            Ok(())
        }
    }

    #[test]
    #[should_panic(expected = "waiting connection 1 can't be read without waiting")]
    fn a_waiting_connection_that_cannot_switch_to_nonblocking_fails() {
        let peer = Script { fail_mode: Some(true), ..Script::new(&[Err(ErrorKind::WouldBlock)]) };
        check_open(&mut VecDeque::from([peer]));
    }

    #[test]
    #[should_panic(expected = "waiting connection 1 can't be read with waiting again")]
    fn a_waiting_connection_that_cannot_switch_back_to_blocking_fails() {
        let peer = Script { fail_mode: Some(false), ..Script::new(&[Err(ErrorKind::WouldBlock)]) };
        check_open(&mut VecDeque::from([peer]));
    }

    #[test]
    fn a_waiting_connection_returns_to_blocking_mode() {
        let mut waiting = VecDeque::from([Script::new(&[Err(ErrorKind::WouldBlock)])]);
        check_open(&mut waiting);
        assert!(!waiting[0].nonblocking.get());
    }

    #[test]
    #[should_panic(expected = "waiting connection 1 was sent \"full\"")]
    fn a_waiting_connection_that_is_sent_something_fails() {
        let told = Script::new(&[Err(ErrorKind::Interrupted), Ok(b"full"), Err(ErrorKind::WouldBlock)]);
        check_open(&mut VecDeque::from([told]));
    }

    #[test]
    fn a_read_error_keeps_bytes_already_read_and_reports_whether_the_connection_closed() {
        for (kind, closed) in [
            (ErrorKind::TimedOut, false),
            (ErrorKind::WouldBlock, false),
            (ErrorKind::ConnectionReset, true),
            (ErrorKind::ConnectionAborted, true),
            (ErrorKind::BrokenPipe, true),
        ] {
            let mut peer = Script::new(&[Ok(b"full"), Err(kind)]);
            assert_eq!(read_until_closed(&mut peer), End { sent: b"full".to_vec(), closed }, "{kind:?}");
        }
    }

    #[test]
    #[should_panic(expected = "a silent connection can't be read")]
    fn an_error_that_is_no_close_fails() {
        read_until_closed(&mut Script::new(&[Err(ErrorKind::PermissionDenied)]));
    }

    #[test]
    #[should_panic(expected = "reported reading 1025 bytes into a 1024-byte buffer")]
    fn a_read_count_larger_than_the_buffer_fails() {
        struct TooManyBytes;
        impl Read for TooManyBytes {
            fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
                Ok(out.len() + 1)
            }
        }
        read_until_closed(&mut TooManyBytes);
    }

    #[test]
    #[should_panic(expected = "lets no client sign in")]
    fn a_server_without_places_is_an_error() {
        Shared::new(Full::ClosesOldestWaiting, 0).run();
    }

    #[test]
    #[should_panic(expected = "more than 65536 bytes")]
    fn a_connection_that_is_sent_data_without_end_fails() {
        read_until_closed(&mut io::repeat(0));
    }
}
