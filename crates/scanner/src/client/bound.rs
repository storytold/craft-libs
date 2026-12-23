//! TCP for discovered scanners. The selected interface is set on the socket before
//! connect and remains set through TLS, transfer and shutdown.
use std::io::{self, Read, Write};
use std::net::{Shutdown, SocketAddr, TcpStream};
use std::num::NonZeroU32;
use std::sync::Arc;
use std::time::{Duration, Instant};

use socket2::{Domain, Protocol, Socket, Type};
use ureq::unversioned::transport::{Buffers, ConnectionDetails, Connector, LazyBuffers, NextTimeout, RustlsConnector, ShutdownHandle, Transport};

fn socket(addr: SocketAddr, link: u32) -> io::Result<Socket> {
    let index = NonZeroU32::new(link).ok_or(io::ErrorKind::InvalidInput)?;
    let socket = Socket::new(Domain::for_address(addr), Type::STREAM, Some(Protocol::TCP))?;
    if addr.is_ipv4() {
        socket.bind_device_by_index_v4(Some(index))?;
    } else {
        socket.bind_device_by_index_v6(Some(index))?;
    }
    Ok(socket)
}

/// Whether this system lets a TCP socket be held to the interface `link`, as every discovered connection is. A kernel
/// without the option, or one that keeps it for privileged processes, refuses; nothing is sent.
pub(super) fn holds_link(link: u32) -> bool {
    socket(SocketAddr::from(([0, 0, 0, 0], 0)), link).is_ok()
}

pub(super) fn connect(details: &ConnectionDetails, addr: SocketAddr, link: u32) -> Result<Option<Box<dyn Transport>>, ureq::Error> {
    let socket = socket(addr, link)?;
    socket.connect_timeout(&addr.into(), *details.timeout.after).map_err(|e| failure(e, details.timeout))?;
    let stream = TcpStream::from(socket);
    stream.set_nodelay(details.config.no_delay())?;
    let stream = Arc::new(Connection(stream));
    let interrupt: Arc<dyn ShutdownHandle> = stream.clone();
    (details.register_shutdown)(Arc::downgrade(&interrupt))?;
    let buffers = LazyBuffers::new(details.config.input_buffer_size(), details.config.output_buffer_size());
    let tcp = BoundTransport { stream, buffers };
    // Pass the original URI and trust configuration to ureq's TLS implementation.
    let transport = RustlsConnector::default().connect(details, Some(tcp))?.ok_or(ureq::Error::ConnectionFailed)?;
    if details.needs_tls() && !transport.is_tls() {
        return Err(ureq::Error::ConnectionFailed);
    }
    Ok(Some(transport.boxed()))
}

#[derive(Debug)]
struct Connection(TcpStream);

impl ShutdownHandle for Connection {
    fn shutdown(&self) {
        let _ = self.0.shutdown(Shutdown::Both);
    }
}

#[derive(Debug)]
struct BoundTransport {
    stream: Arc<Connection>,
    buffers: LazyBuffers,
}

fn failure(error: io::Error, timeout: NextTimeout) -> ureq::Error {
    match error.kind() {
        io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock => ureq::Error::Timeout(timeout.reason),
        _ => ureq::Error::Io(error),
    }
}

fn limit(timeout: NextTimeout) -> Result<Option<Duration>, ureq::Error> {
    if timeout.after.is_not_happening() {
        Ok(None)
    } else if timeout.after.is_zero() {
        Err(ureq::Error::Timeout(timeout.reason))
    } else {
        Ok(Some(*timeout.after))
    }
}

/// One read (`read`, given its time limit) within `wait`. Linux does not restart a timed socket read that a handled
/// signal interrupts, so it is tried again with the time `elapsed` leaves of `wait`: signals cannot lengthen the wait,
/// and none left is a timeout. A read without a limit keeps its interruption, as ureq's own TCP transport does.
fn read_within(
    wait: Option<Duration>,
    mut elapsed: impl FnMut() -> Duration,
    mut read: impl FnMut(Option<Duration>) -> io::Result<usize>,
) -> io::Result<usize> {
    let mut left = wait;
    loop {
        match (read(left), wait) {
            (Err(error), Some(wait)) if error.kind() == io::ErrorKind::Interrupted => {
                let rest = wait.saturating_sub(elapsed());
                if rest.is_zero() {
                    return Err(io::ErrorKind::TimedOut.into());
                }
                left = Some(rest);
            }
            (result, _) => return result,
        }
    }
}

impl Transport for BoundTransport {
    fn buffers(&mut self) -> &mut dyn Buffers {
        &mut self.buffers
    }

    fn transmit_output(&mut self, amount: usize, timeout: NextTimeout) -> Result<(), ureq::Error> {
        let timeout = timeout.for_write();
        self.stream.0.set_write_timeout(limit(timeout)?)?;
        let bytes = self.buffers.output().get(..amount).ok_or(ureq::Error::ConnectionFailed)?;
        (&self.stream.0).write_all(bytes).map_err(|error| failure(error, timeout))
    }

    fn await_input(&mut self, timeout: NextTimeout) -> Result<bool, ureq::Error> {
        let timeout = timeout.for_read();
        let wait = limit(timeout)?;
        let started = Instant::now();
        let Self { stream, buffers } = self;
        let read = read_within(
            wait,
            || started.elapsed(),
            |left| {
                stream.0.set_read_timeout(left)?;
                (&stream.0).read(buffers.input_append_buf())
            },
        );
        let count = read.map_err(|error| failure(error, timeout))?;
        buffers.input_appended(count);
        Ok(count != 0)
    }

    fn is_open(&mut self) -> bool {
        // Do not pool a discovered connection. Recheck its route for the next request.
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug)]
    struct Loopback(u32);

    impl Connector<()> for Loopback {
        type Out = Box<dyn Transport>;

        fn connect(&self, details: &ConnectionDetails, _: Option<()>) -> Result<Option<Self::Out>, ureq::Error> {
            let addr = details.addrs[0];
            assert!(addr.ip().is_loopback());
            super::connect(details, addr, self.0)
        }
    }

    /// The loopback interface, where this system lets this process hold a socket to one. A system that keeps that for
    /// privileged processes, or has no such option, is supported (discovery reports `Unsupported` there and a scanner's
    /// address still works), so it has no held socket for these tests to check: they skip through the test kit, which
    /// fails them where `CRAFT_TEST_REQUIRED` is 1. That discovery refuses there has tests of its own. Any other refusal
    /// fails the test.
    fn loopback() -> Option<u32> {
        let name = if cfg!(target_os = "macos") { "lo0" } else { "lo" };
        let link = nix::net::if_::if_nametoindex(name).unwrap();
        match socket(SocketAddr::from(([127, 0, 0, 1], 0)), link) {
            Ok(_) => Some(link),
            Err(e) if e.kind() == io::ErrorKind::PermissionDenied || e.raw_os_error() == Some(nix::errno::Errno::ENOPROTOOPT as i32) => {
                let _ = craft_testkit::skip::skip(
                    "this system does not let this process hold a socket to an interface",
                    craft_testkit::skip::REQUIRED_VAR,
                );
                None
            }
            Err(e) => panic!("the loopback interface took no socket: {e}"),
        }
    }

    #[test]
    fn interface_bound_transport_reads_http_and_never_sends_plaintext_for_https() {
        use std::net::TcpListener;
        let Some(link) = loopback() else { return };
        for secure in [false, true] {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let addr = listener.local_addr().unwrap();
            let server = std::thread::spawn(move || {
                let mut stream = super::super::transfer_tests::accept_request(&listener, "bound transport");
                let mut first = [0; 3];
                stream.read_exact(&mut first).unwrap();
                if secure {
                    assert_eq!(first[0], 22, "expected a TLS handshake");
                } else {
                    assert_eq!(&first, b"GET");
                    let mut head = std::io::BufReader::new(&stream);
                    let mut line = String::new();
                    while std::io::BufRead::read_line(&mut head, &mut line).unwrap() != 0 && !line.trim().is_empty() {
                        line.clear();
                    }
                    stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nOK").unwrap();
                }
            });
            let config = ureq::Agent::config_builder().proxy(None).timeout_global(Some(Duration::from_secs(5))).build();
            let agent = ureq::Agent::with_parts(config, Loopback(link), super::super::LanResolver::default());
            let scheme = if secure { "https" } else { "http" };
            let reply = agent.get(format!("{scheme}://{addr}/eSCL")).call();
            server.join().unwrap();
            if secure {
                assert!(reply.is_err(), "TLS must fail when the peer offers no certificate");
            } else {
                assert_eq!(reply.unwrap().body_mut().read_to_string().unwrap(), "OK");
            }
        }
    }

    #[test]
    fn a_timed_read_a_signal_interrupts_is_tried_again_within_the_time_that_is_left() {
        let interrupted = || Err(io::ErrorKind::Interrupted.into());
        let limit = Some(Duration::from_secs(5));
        // Two interruptions, then the scanner's bytes: they are read, and each new wait is shorter than the last.
        let mut spent = [Duration::from_secs(1), Duration::from_secs(3)].into_iter();
        let mut replies = vec![Ok(4), interrupted(), interrupted()];
        let mut waits = Vec::new();
        let read = read_within(
            limit,
            || spent.next().unwrap(),
            |left| {
                waits.push(left);
                replies.pop().unwrap()
            },
        );
        assert_eq!(read.unwrap(), 4);
        assert!(waits.len() == 3 && waits.windows(2).all(|pair| pair[1] < pair[0]), "{waits:?}");
        // Interrupted until the time is up: a timeout, not one more wait.
        let late = read_within(limit, || Duration::from_secs(5), |_| interrupted());
        assert_eq!(late.unwrap_err().kind(), io::ErrorKind::TimedOut);
        // A read without a limit keeps its interruption.
        let unlimited = read_within(None, || Duration::ZERO, |_| interrupted());
        assert_eq!(unlimited.unwrap_err().kind(), io::ErrorKind::Interrupted);
    }

    #[test]
    fn interface_bound_socket_uses_the_selected_index_before_connect() {
        let Some(link) = loopback() else { return };
        for addr in ["127.0.0.1:0", "[::1]:0"] {
            let addr: SocketAddr = addr.parse().unwrap();
            let bound = match socket(addr, link) {
                // A system without IPv6 has no such socket to hold: the IPv4 half above is still checked.
                Err(e) if addr.is_ipv6() && e.raw_os_error() == Some(nix::errno::Errno::EAFNOSUPPORT as i32) => {
                    let _ = craft_testkit::skip::skip("this system has no IPv6", craft_testkit::skip::REQUIRED_VAR);
                    continue;
                }
                bound => bound.unwrap(),
            };
            let selected = if addr.is_ipv4() { bound.device_index_v4() } else { bound.device_index_v6() };
            assert_eq!(selected.unwrap(), NonZeroU32::new(link));
            assert!(socket(addr, 0).is_err());
        }
    }
}
