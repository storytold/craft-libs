//! The places a server gives its connections, counted apart for signed-in clients and for connections that have not
//! signed in yet.
//!
//! A connection takes a waiting place when it is accepted ([`Connections::admit`]) and a signed-in place once it has
//! shown the token ([`Seat::sign_in`]). When every waiting place is taken, a new connection takes the place of the one
//! that has waited longest, which is closed. Connections that never sign in therefore do not keep a client with the
//! token out, and a signed-in connection is never closed for another one. A new connection is refused only while every
//! signed-in place is taken, or while every waiting place is taken and as many closed connections have not ended yet.

use std::collections::VecDeque;
use std::net::{Shutdown, TcpStream};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// Closes a waiting connection.
type Close = Box<dyn FnOnce() + Send>;

/// The places of one server. Clones share them.
#[derive(Clone)]
pub struct Connections {
    places: Arc<Mutex<Places>>,
    max_signed_in: usize,
    max_waiting: usize,
}

#[derive(Default)]
struct Places {
    signed_in: usize,
    /// The connections that have not signed in, the one that has waited longest first.
    waiting: VecDeque<(u64, Close)>,
    /// Connections closed for a newer one whose [`Seat`] still exists.
    ending: usize,
    next: u64,
}

/// Why a connection gets no place.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Refused {
    /// As many clients are signed in as the server serves at once.
    Full,
    /// No connection can wait to sign in now: as many as may wait were closed for newer ones and have not ended yet,
    /// or the server lets none wait.
    Waiting,
    /// The connection was closed for a newer one before it signed in.
    Closed,
}

impl Connections {
    /// Places for `max_signed_in` signed-in clients and, beside them, `max_waiting` connections that have not signed in.
    pub fn new(max_signed_in: usize, max_waiting: usize) -> Self {
        Self { places: Arc::default(), max_signed_in, max_waiting }
    }

    fn lock(&self) -> MutexGuard<'_, Places> {
        self.places.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Why [`Self::admit`] would refuse a connection now, or `None` when it would admit one. A server that starts a
    /// connection's thread before it admits the connection asks first, so refused connections start no threads.
    pub fn refusal(&self) -> Option<Refused> {
        self.refusal_in(&self.lock())
    }

    fn refusal_in(&self, places: &Places) -> Option<Refused> {
        if places.signed_in >= self.max_signed_in {
            Some(Refused::Full)
        } else if places.waiting.len() >= self.max_waiting && places.ending >= self.max_waiting {
            Some(Refused::Waiting)
        } else {
            None
        }
    }

    /// Give a new connection a waiting place, closing the connection that has waited longest when all are taken.
    ///
    /// `close` must end the connection's reads and writes without waiting. It runs at most once, on the thread that
    /// admits the newer connection, and only while this one has not signed in. At most `max_waiting` closed connections
    /// may still hold their [`Seat`]; past that a new connection is refused, so connections that arrive faster than
    /// closed ones end do not add threads without limit.
    pub fn admit(&self, close: impl FnOnce() + Send + 'static) -> Result<Seat, Refused> {
        let mut places = self.lock();
        if let Some(refused) = self.refusal_in(&places) {
            return Err(refused);
        }
        let mut oldest = None;
        if places.waiting.len() >= self.max_waiting {
            oldest = places.waiting.pop_front();
            places.ending += 1;
        }
        let id = places.next;
        places.next += 1;
        places.waiting.push_back((id, Box::new(close)));
        drop(places);
        let seat = Seat { connections: self.clone(), id, place: Place::Waiting };
        if let Some((_, close)) = oldest {
            close();
        }
        Ok(seat)
    }

    /// [`Self::admit`] for a TCP connection: it is closed with [`close_tcp`], which ends a read or a write that waits on
    /// another thread. The place does not keep the socket open: it closes when the last [`Arc`] of `stream` is dropped.
    /// Read and write through `stream` and not through a `try_clone` of it, which child processes inherit on Windows
    /// (rust-lang/rust#70719).
    pub fn admit_tcp(&self, stream: &Arc<TcpStream>) -> Result<Seat, Refused> {
        let stream = Arc::downgrade(stream);
        self.admit(move || {
            if let Some(stream) = stream.upgrade() {
                close_tcp(&stream);
            }
        })
    }
}

/// Close a TCP connection for every handle to it: shut its socket down both ways and end the reads and writes that wait
/// on it on other threads. Windows ends those only when they are canceled too; a shutdown alone leaves them waiting up
/// to their time limit.
pub fn close_tcp(stream: &TcpStream) {
    let _ = stream.shutdown(Shutdown::Both);
    // After the shutdown, so that a read or a write that starts now fails instead of waiting.
    #[cfg(windows)]
    craft_win32::socket::cancel_io(stream);
}

/// One connection's place in [`Connections`]. Dropping it frees the place.
pub struct Seat {
    connections: Connections,
    id: u64,
    place: Place,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Place {
    /// Waiting to sign in, or closed for a newer connection.
    Waiting,
    SignedIn,
    /// Freed by [`Seat::release`].
    Freed,
}

impl Seat {
    /// The client showed the token: move the connection from its waiting place to a signed-in one. Call this before the
    /// reply that tells the client it is signed in. A second call changes nothing.
    pub fn sign_in(&mut self) -> Result<(), Refused> {
        if self.is_signed_in() {
            return Ok(());
        }
        let mut places = self.connections.lock();
        let Some(at) = places.waiting.iter().position(|(id, _)| *id == self.id) else {
            return Err(Refused::Closed);
        };
        if places.signed_in >= self.connections.max_signed_in {
            return Err(Refused::Full);
        }
        let close = places.waiting.remove(at);
        places.signed_in += 1;
        drop(places);
        drop(close);
        self.place = Place::SignedIn;
        Ok(())
    }

    /// Whether the connection has signed in.
    pub fn is_signed_in(&self) -> bool {
        self.place == Place::SignedIn
    }

    /// Free the place, and run `last` when this was the only signed-in connection. No other connection signs in while
    /// `last` runs, so it can undo what signed-in clients left behind. `last` must not use these [`Connections`].
    pub fn release(mut self, last: impl FnOnce()) {
        if !self.is_signed_in() {
            return;
        }
        self.place = Place::Freed;
        let mut places = self.connections.lock();
        places.signed_in -= 1;
        if places.signed_in == 0 {
            last();
        }
    }
}

impl Drop for Seat {
    fn drop(&mut self) {
        if self.place == Place::Freed {
            return;
        }
        let mut places = self.connections.lock();
        if self.place == Place::SignedIn {
            places.signed_in -= 1;
            return;
        }
        let close = match places.waiting.iter().position(|(id, _)| *id == self.id) {
            Some(at) => places.waiting.remove(at),
            None => {
                places.ending -= 1;
                None
            }
        };
        drop(places);
        drop(close);
    }
}

/// Read and drop what a refused peer has sent so far, at most 64 KiB, without waiting for more, and put the socket back
/// in blocking mode. Call it after the refusal is written and before the socket closes: closing a socket with input left
/// unread resets the connection, and the peer may then see the reset instead of the refusal.
pub fn discard_received(mut stream: &TcpStream) {
    use std::io::Read;

    if stream.set_nonblocking(true).is_err() {
        return;
    }
    let mut sink = [0; 1024];
    for _ in 0..64 {
        if !matches!(stream.read(&mut sink), Ok(1..)) {
            break;
        }
    }
    let _ = stream.set_nonblocking(false);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::{Receiver, channel};

    /// `count` waiting connections, and a receiver that gets the number of each one that is closed.
    fn waiting(connections: &Connections, count: usize) -> (Vec<Seat>, Receiver<usize>) {
        let (closed, closes) = channel();
        let seats = (0..count).map(|n| {
            let closed = closed.clone();
            connections.admit(move || closed.send(n).unwrap()).ok().unwrap()
        });
        (seats.collect(), closes)
    }

    #[test]
    fn a_new_connection_takes_the_place_of_the_one_that_waited_longest() {
        let connections = Connections::new(2, 3);
        let (mut seats, closes) = waiting(&connections, 5);
        assert_eq!(closes.try_iter().collect::<Vec<_>>(), [0, 1]);
        assert_eq!(seats[0].sign_in(), Err(Refused::Closed), "a closed connection can't sign in");
        assert_eq!(seats[2].sign_in(), Ok(()), "one that still waits can");
        assert_eq!(seats[2].sign_in(), Ok(()), "a second call changes nothing");
    }

    #[test]
    fn closing_a_tcp_connection_ends_the_read_that_waits_on_it() {
        use std::io::Read;
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let connect = || {
            let peer = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
            (peer, Arc::new(listener.accept().unwrap().0))
        };
        let connections = Connections::new(1, 1);
        let (_silent, waits) = connect();
        // Only stops a hung test.
        waits.set_read_timeout(Some(std::time::Duration::from_secs(60))).unwrap();
        let _seat = connections.admit_tcp(&waits).ok().unwrap();
        let reads = std::thread::spawn(move || (&*waits).read(&mut [0; 1]));
        let (_newer, stream) = connect();
        let _newer_seat = connections.admit_tcp(&stream).ok().unwrap();
        let read = reads.join().unwrap();
        assert!(!matches!(&read, Err(e) if matches!(e.kind(), std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock)), "{read:?}");
    }

    #[test]
    fn a_waiting_place_does_not_keep_a_dropped_connection_open() {
        use std::io::Read;
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let mut peer = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        // Only stops a hung test.
        peer.set_read_timeout(Some(std::time::Duration::from_secs(20))).unwrap();
        let stream = Arc::new(listener.accept().unwrap().0);
        let connections = Connections::new(1, 1);
        let _seat = connections.admit_tcp(&stream).ok().unwrap();
        drop(stream);
        assert_eq!(peer.read(&mut [0; 1]).unwrap(), 0);
        let mut newer = connections.admit(|| {}).ok().unwrap();
        assert_eq!(newer.sign_in(), Ok(()), "a newer connection takes the place of the dropped one");
    }

    #[test]
    #[expect(clippy::disallowed_methods, reason = "the test closes the connection through a second handle")]
    fn closing_a_tcp_connection_ends_the_write_that_waits_on_it() {
        use std::io::{ErrorKind, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let _never_reads = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let mut waits = listener.accept().unwrap().0;
        // Only stops a hung test.
        waits.set_write_timeout(Some(std::time::Duration::from_secs(60))).unwrap();
        let handle = waits.try_clone().unwrap();
        let chunk = [0; 64 * 1024];
        // Fill the buffers, so that the next write waits.
        waits.set_nonblocking(true).unwrap();
        let full = loop {
            if let Err(e) = waits.write(&chunk) {
                break e;
            }
        };
        assert_eq!(full.kind(), ErrorKind::WouldBlock);
        waits.set_nonblocking(false).unwrap();
        let (starts, started) = channel();
        let writes = std::thread::spawn(move || {
            starts.send(()).unwrap();
            loop {
                if let Err(e) = waits.write(&chunk) {
                    break e;
                }
            }
        });
        started.recv().unwrap();
        // Canceling finds the write once it waits, and leaves it waiting while the socket is open.
        #[cfg(windows)]
        while !craft_win32::socket::cancel_io(&handle) {
            assert!(!writes.is_finished(), "the write waits for the peer");
            std::thread::yield_now();
        }
        close_tcp(&handle);
        let ended = writes.join().unwrap();
        assert!(!matches!(ended.kind(), ErrorKind::TimedOut | ErrorKind::WouldBlock), "{ended:?}");
    }

    #[test]
    fn input_sent_before_a_refusal_does_not_reset_the_connection() {
        use std::io::{Read, Write};
        use std::net::TcpListener;
        use std::time::Duration;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        client.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
        let (mut refused, _) = listener.accept().unwrap();
        client.write_all(b"a request\n").unwrap();
        // Waits until the request has arrived.
        refused.peek(&mut [0u8; 1]).unwrap();
        refused.write_all(b"a refusal\n").unwrap();
        discard_received(&refused);
        drop(refused);
        let mut said = String::new();
        client.read_to_string(&mut said).unwrap();
        assert_eq!(said, "a refusal\n");
    }

    #[test]
    fn a_signed_in_connection_is_not_closed_for_another() {
        let connections = Connections::new(2, 1);
        let mut signed_in = connections.admit(|| panic!("closed while signed in")).ok().unwrap();
        signed_in.sign_in().unwrap();
        let (seats, closes) = waiting(&connections, 2);
        assert_eq!(closes.try_iter().collect::<Vec<_>>(), [0]);
        drop(seats);
        assert!(signed_in.is_signed_in());
    }

    #[test]
    fn signed_in_places_are_limited_when_a_connection_arrives_and_when_it_signs_in() {
        let connections = Connections::new(1, 2);
        let (mut seats, _closes) = waiting(&connections, 2);
        seats[0].sign_in().unwrap();
        assert_eq!(connections.refusal(), Some(Refused::Full));
        assert_eq!(seats[1].sign_in(), Err(Refused::Full));
        assert_eq!(connections.admit(|| {}).err(), Some(Refused::Full));
        drop(seats.remove(0));
        assert_eq!(seats[0].sign_in(), Ok(()), "a freed place is given out");
    }

    #[test]
    fn closed_connections_that_have_not_ended_are_limited() {
        let connections = Connections::new(1, 2);
        let (mut seats, closes) = waiting(&connections, 3);
        assert_eq!(connections.refusal(), None, "a new one would close another");
        seats.push(connections.admit(|| {}).ok().unwrap());
        assert_eq!(connections.refusal(), Some(Refused::Waiting));
        assert_eq!(connections.admit(|| {}).err(), Some(Refused::Waiting));
        assert_eq!(closes.try_iter().count(), 2, "a refused connection closes none");
        drop(seats.remove(0));
        assert!(connections.admit(|| {}).is_ok(), "one ended, so a new connection is admitted");
        assert_eq!(Connections::new(1, 0).admit(|| {}).err(), Some(Refused::Waiting), "none may wait");
    }

    #[test]
    fn only_the_last_signed_in_connection_runs_the_release_step() {
        let connections = Connections::new(2, 3);
        let (mut seats, _closes) = waiting(&connections, 3);
        seats[0].sign_in().unwrap();
        seats[1].sign_in().unwrap();
        let released: Vec<bool> = seats
            .into_iter()
            .rev()
            .map(|seat| {
                let mut last = false;
                seat.release(|| {
                    last = true;
                    assert!(connections.places.try_lock().is_err(), "another connection could sign in meanwhile");
                });
                last
            })
            .collect();
        assert_eq!(released, [false, false, true], "the waiting one, then the two signed-in ones");
        assert_eq!(connections.lock().signed_in, 0);
    }
}
