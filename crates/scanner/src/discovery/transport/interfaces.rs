use std::collections::BTreeSet;
use std::io::{self, IoSliceMut};
use std::net::{Ipv4Addr, UdpSocket};
use std::os::fd::{AsFd, AsRawFd};
use std::time::{Duration, Instant};

use nix::ifaddrs::getifaddrs;
use nix::net::if_::{InterfaceFlags, if_nametoindex};
use nix::sys::socket::{AddressFamily, ControlMessageOwned, MsgFlags, SockFlag, SockType, SockaddrIn, bind, recvmsg, setsockopt, socket, sockopt};

use super::onlink::{GROUP, Subnet, accepted};
use super::{Posted, Sent, record};

/// Room for the packet-information control messages, aligned for `cmsghdr`.
#[repr(C, align(16))]
struct Control([u8; 128]);
const _: () = assert!(align_of::<Control>() >= align_of::<nix::libc::cmsghdr>());

/// A datagram from the expected source port: its receiving interface, source, destination and length.
struct Reply {
    link: u32,
    source: Ipv4Addr,
    destination: Ipv4Addr,
    len: usize,
}

/// The mDNS port: the browse listens on it when it can, and only replies sent from it count.
const MDNS_PORT: u16 = 5353;

fn listener() -> io::Result<UdpSocket> {
    listener_on(MDNS_PORT)
}

/// A packet-information socket on `port`, or on a port the system picks when `port` is taken.
fn listener_on(port: u16) -> io::Result<UdpSocket> {
    #[cfg(target_vendor = "apple")]
    let flags = SockFlag::empty();
    #[cfg(not(target_vendor = "apple"))]
    let flags = SockFlag::SOCK_CLOEXEC;
    let fd = socket(AddressFamily::Inet, SockType::Datagram, flags, None)?;
    #[cfg(target_vendor = "apple")]
    rustix::io::fcntl_setfd(&fd, rustix::io::FdFlags::CLOEXEC)?;
    setsockopt(&fd, sockopt::ReuseAddr, &true)?;
    bind(fd.as_raw_fd(), &SockaddrIn::new(0, 0, 0, 0, port)).or_else(|_| bind(fd.as_raw_fd(), &SockaddrIn::new(0, 0, 0, 0, 0)))?;
    #[cfg(any(target_os = "android", target_os = "linux", target_vendor = "apple"))]
    setsockopt(&fd, sockopt::Ipv4PacketInfo, &true)?;
    #[cfg(any(target_os = "freebsd", target_os = "dragonfly", target_os = "openbsd"))]
    setsockopt(&fd, sockopt::Ipv4RecvIf, &true)?;
    #[cfg(any(target_os = "freebsd", target_os = "dragonfly", target_os = "openbsd"))]
    setsockopt(&fd, sockopt::Ipv4RecvDstAddr, &true)?;
    let socket = UdpSocket::from(fd);
    socket.set_multicast_ttl_v4(255)?;
    socket.set_read_timeout(Some(Duration::from_millis(80)))?;
    Ok(socket)
}

/// The next datagram, or `None` for one not sent from `peer_port` ([`MDNS_PORT`] outside tests) or cut short.
fn packet(socket: &UdpSocket, bytes: &mut [u8], control: &mut [u8], peer_port: u16) -> io::Result<Option<Reply>> {
    let mut data = [IoSliceMut::new(bytes)];
    let msg = recvmsg::<SockaddrIn>(socket.as_raw_fd(), &mut data, Some(control), MsgFlags::empty())?;
    let Some(source) = msg.address.filter(|a| a.port() == peer_port) else { return Ok(None) };
    if msg.flags.contains(MsgFlags::MSG_TRUNC) {
        return Ok(None);
    }
    let (mut link, mut destination) = (None, None);
    for ancillary in msg.cmsgs()? {
        match ancillary {
            #[cfg(any(target_os = "android", target_os = "linux"))]
            ControlMessageOwned::Ipv4PacketInfo(info) => {
                link = u32::try_from(info.ipi_ifindex).ok();
                destination = Some(Ipv4Addr::from(u32::from_be(info.ipi_addr.s_addr)));
            }
            #[cfg(target_vendor = "apple")]
            ControlMessageOwned::Ipv4PacketInfo(info) => {
                link = Some(info.ipi_ifindex);
                destination = Some(Ipv4Addr::from(u32::from_be(info.ipi_addr.s_addr)));
            }
            #[cfg(any(target_os = "freebsd", target_os = "dragonfly", target_os = "openbsd"))]
            ControlMessageOwned::Ipv4RecvIf(info) => link = Some(u32::from(info.sdl_index)),
            #[cfg(any(target_os = "freebsd", target_os = "dragonfly", target_os = "openbsd"))]
            ControlMessageOwned::Ipv4RecvDstAddr(addr) => destination = Some(Ipv4Addr::from(u32::from_be(addr.s_addr))),
            _ => {}
        }
    }
    Ok(link.zip(destination).map(|(link, destination)| Reply { link, source: source.ip(), destination, len: msg.bytes }))
}

/// The IPv4 subnets of each interface, by interface index, for deciding which link routes an address; none when
/// they cannot be read.
pub(in crate::discovery) fn subnets_by_link() -> Vec<Subnet> {
    subnets().unwrap_or_default()
}

/// The IPv4 subnets of each interface that is up, by interface index.
fn subnets() -> io::Result<Vec<Subnet>> {
    let ipv4 = |a: Option<nix::sys::socket::SockaddrStorage>| a.and_then(|a| a.as_sockaddr_in().map(SockaddrIn::ip));
    Ok(getifaddrs()?
        .filter_map(|adapter| {
            subnet_of(adapter.flags, ipv4(adapter.address), ipv4(adapter.netmask), || if_nametoindex(adapter.interface_name.as_str()).ok())
        })
        .collect())
}

/// The subnet of one interface address, on its link (`link`). An interface that is down routes nothing, though it may
/// keep its address, so it has none; one that is up has its subnet whether or not it can send multicast.
fn subnet_of(flags: InterfaceFlags, address: Option<Ipv4Addr>, mask: Option<Ipv4Addr>, link: impl FnOnce() -> Option<u32>) -> Option<Subnet> {
    if !flags.contains(InterfaceFlags::IFF_UP) {
        return None;
    }
    let (address, mask) = (address?, mask?);
    Some(Subnet { link: link()?, address, prefix: u8::try_from(u32::from(mask).leading_ones()).unwrap_or(32) })
}

/// The interfaces a browse queries on: those where the shared listener joined the mDNS group, and those where the
/// join failed, which are still queried, from a port off the mDNS port, for unicast replies (RFC 6762 §5.1).
#[derive(Debug, Default)]
struct Routes {
    shared: BTreeSet<(Ipv4Addr, u32)>,
    unicast: BTreeSet<(Ipv4Addr, u32)>,
}

fn routes(candidates: impl IntoIterator<Item = (Ipv4Addr, u32)>, mut join: impl FnMut(&(Ipv4Addr, u32)) -> bool) -> Routes {
    let mut routes = Routes::default();
    for ip in candidates {
        if routes.shared.contains(&ip) || routes.unicast.contains(&ip) {
            continue;
        }
        if join(&ip) {
            routes.shared.insert(ip);
        } else {
            routes.unicast.insert(ip);
        }
    }
    routes
}

/// Send the questions on every multicast interface and hand on the replies. `routes` gets the links' subnets as this
/// exchange found them, before any reply.
pub(in crate::discovery) fn exchange(
    questions: &[Vec<u8>],
    cancelled: &impl Fn() -> bool,
    routes: impl FnOnce(Vec<Subnet>, std::collections::BTreeSet<u32>),
    mut receive: impl FnMut(u32, &[u8]),
) -> Result<Sent, String> {
    let socket = listener().map_err(|e| e.to_string())?;
    let flags = InterfaceFlags::IFF_UP | InterfaceFlags::IFF_MULTICAST;
    let candidates = getifaddrs()
        .map_err(|e| e.to_string())?
        .filter(|adapter| adapter.flags.contains(flags) && !adapter.flags.contains(InterfaceFlags::IFF_LOOPBACK))
        .filter_map(|adapter| {
            let ip = adapter.address.and_then(|a| a.as_sockaddr_in().map(SockaddrIn::ip))?;
            Some((ip, if_nametoindex(adapter.interface_name.as_str()).ok()?))
        })
        .collect::<Vec<_>>();
    // The link each interface address belongs to, as replies name it, so what was sent can be told by link.
    let joined = self::routes(candidates.iter().copied(), |&(ip, link)| {
        rustix::net::sockopt::set_ip_add_membership_with_ifindex(&socket, &GROUP, &ip, link).is_ok()
    });
    let shared_on_mdns = socket.local_addr().map_err(|e| e.to_string())?.port() == MDNS_PORT;
    let unicast =
        (shared_on_mdns && !joined.unicast.is_empty()).then(|| listener_on(0).and_then(|s| s.set_nonblocking(true).map(|()| s)).ok()).flatten();
    let send = || {
        let mut sent = Posted::new();
        let ways = joined.shared.iter().map(|ip| (&socket, ip)).chain(joined.unicast.iter().filter_map(|ip| {
            let from = if shared_on_mdns { unicast.as_ref()? } else { &socket };
            Some((from, ip))
        }));
        for (from, &(ip, link)) in ways {
            if rustix::net::sockopt::set_ip_multicast_if_with_ifindex(from, &GROUP, &ip, link).is_ok() {
                for (place, question) in questions.iter().enumerate() {
                    if from.send_to(question, (GROUP, MDNS_PORT)).is_ok() {
                        sent.insert((link, place));
                    }
                }
            }
        }
        sent
    };
    let subnets = subnets().map_err(|e| e.to_string())?;
    routes(subnets.clone(), candidates.iter().map(|(_, link)| *link).collect());
    let mut sent = Sent::new();
    socket.set_nonblocking(true).map_err(|e| e.to_string())?;
    let sockets = std::iter::once(&socket).chain(unicast.as_ref()).collect::<Vec<_>>();
    record(&mut sent, send(), true);
    let start = Instant::now();
    let deadline = start + Duration::from_millis(1700);
    let mut repeated = false;
    let mut bytes = [0; 9000];
    let mut control = Control([0; 128]);
    let mut blocked = false;
    let mut deliver = |link, bytes: &[u8]| {
        let before = Instant::now();
        receive(link, bytes);
        blocked |= before < deadline && Instant::now() >= deadline;
    };
    while !cancelled() && Instant::now() < deadline {
        if !repeated && start.elapsed() >= Duration::from_secs(1) {
            record(&mut sent, send(), false);
            repeated = true;
        }
        let wait = deadline.saturating_duration_since(Instant::now()).min(Duration::from_millis(80));
        if !readable(&sockets, wait).map_err(|e| e.to_string())? {
            deliver(0, &[]);
        } else {
            for from in &sockets {
                drain(from, (&mut bytes, &mut control.0), MDNS_PORT, &subnets, (cancelled, deadline), &mut deliver).map_err(|e| e.to_string())?;
            }
        }
    }
    // A callback or a busy pass can exhaust the window with a reply still
    // queued. A missed reply must never qualify a guessed TXT default.
    settle_window(&mut sent, blocked, readable(&sockets, Duration::ZERO).map_err(|e| e.to_string())?);
    Ok(sent)
}

fn settle_window(sent: &mut Sent, blocked: bool, queued: bool) {
    if blocked || queued {
        sent.values_mut().for_each(|full| *full = false);
    }
}

fn readable(sockets: &[&UdpSocket], wait: Duration) -> io::Result<bool> {
    use nix::poll::{PollFd, PollFlags, poll};
    let mut fds = sockets.iter().map(|s| PollFd::new(s.as_fd(), PollFlags::POLLIN)).collect::<Vec<_>>();
    match poll(&mut fds[..], wait.as_millis().min(u128::from(u16::MAX)) as u16) {
        Ok(n) => Ok(n != 0),
        Err(nix::errno::Errno::EINTR) => Ok(false),
        Err(e) => Err(e.into()),
    }
}

/// The most datagrams one pass reads from the off-port socket, so a socket kept busy cannot hold up the shared
/// socket's reads or the repeated query.
const MOST_PER_PASS: usize = 32;

/// Read what waits on the non-blocking off-port `socket`, giving `receive` each accepted reply: at most
/// [`MOST_PER_PASS`] datagrams, none once the browse is cancelled or past its `deadline`. Returns how many were read.
fn drain(
    socket: &UdpSocket,
    (bytes, control): (&mut [u8], &mut [u8]),
    peer_port: u16,
    subnets: &[Subnet],
    (cancelled, deadline): (&impl Fn() -> bool, Instant),
    receive: &mut impl FnMut(u32, &[u8]),
) -> io::Result<usize> {
    let mut read = 0;
    while read < MOST_PER_PASS && !cancelled() && Instant::now() < deadline {
        let reply = match packet(socket, bytes, control, peer_port) {
            Ok(reply) => reply,
            Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted) => break,
            Err(e) => return Err(e),
        };
        read += 1;
        if let Some(reply) = reply.filter(|r| accepted(r.source, r.destination, r.link, subnets)) {
            receive(reply.link, &bytes[..reply.len]);
        }
    }
    Ok(read)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn multicast_descriptor_closes_on_exec() {
        let socket = listener().unwrap();
        assert!(rustix::io::fcntl_getfd(&socket).unwrap().contains(rustix::io::FdFlags::CLOEXEC));
    }

    #[test]
    fn an_interface_that_is_down_has_no_subnet_though_it_keeps_its_address() {
        let (address, mask) = (Some(Ipv4Addr::new(192, 168, 1, 30)), Some(Ipv4Addr::new(255, 255, 255, 0)));
        let down = InterfaceFlags::IFF_MULTICAST;
        assert_eq!(subnet_of(down, address, mask, || Some(3)), None, "a down interface took part in the route snapshot");
        // Up without multicast still routes traffic.
        let up = subnet_of(InterfaceFlags::IFF_UP, address, mask, || Some(3));
        assert_eq!(up, Some(Subnet { link: 3, address: Ipv4Addr::new(192, 168, 1, 30), prefix: 24 }));
    }

    #[test]
    fn blocked_callbacks_or_queued_replies_cannot_settle_txt() {
        for (blocked, queued) in [(true, false), (false, true), (false, false)] {
            let mut sent = Sent::from([((1, 0), true), ((2, 0), false)]);
            settle_window(&mut sent, blocked, queued);
            assert_eq!(sent[&(1, 0)], !blocked && !queued);
            assert!(!sent[&(2, 0)]);
        }
    }

    #[test]
    fn two_interfaces_with_the_same_address_are_both_selected() {
        let ip = Ipv4Addr::new(192, 168, 1, 1);
        let selected = routes([(ip, 1), (ip, 2)], |&(_, link)| link == 1);
        assert!(selected.shared.contains(&(ip, 1)) && selected.unicast.contains(&(ip, 2)));
    }

    #[test]
    fn a_unicast_reply_is_ready_even_when_the_shared_socket_is_idle() {
        let idle = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let other = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        idle.send_to(b"reply", other.local_addr().unwrap()).unwrap();
        assert!(readable(&[&idle, &other], Duration::from_secs(60)).unwrap());
        assert!(readable(&[&idle, &other], Duration::ZERO).unwrap());
    }

    #[test]
    fn an_interface_that_cannot_join_the_group_is_still_queried_for_unicast_replies() {
        let (home, lab) = (Ipv4Addr::new(192, 168, 1, 20), Ipv4Addr::new(10, 0, 0, 5));
        let (home, lab) = ((home, 1), (lab, 2));
        let found = routes([home, lab, home], |ip| *ip == home);
        assert_eq!(found.shared, BTreeSet::from([home]), "{found:?}");
        assert_eq!(found.unicast, BTreeSet::from([lab]), "the interface that could not join is never queried: {found:?}");
        // The only interface cannot join: the browse still has somewhere to send.
        let alone = routes([lab], |_| false);
        assert!(alone.shared.is_empty() && alone.unicast.contains(&lab), "{alone:?}");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_unicast_reply_reports_its_real_source_destination_and_link() {
        // Ports the system picks, so a local mDNS responder holding 5353 cannot fail the test.
        let receiver = listener_on(0).unwrap();
        let port = receiver.local_addr().unwrap().port();
        // A responder on another loopback address, and a stranger whose datagram arrives first. Both are bound to the
        // same address without reuse while both are open, so the system gives them different ports, and only the port
        // tells them apart.
        let from = || {
            let sender = UdpSocket::bind((Ipv4Addr::new(127, 0, 0, 2), 0)).unwrap();
            let sender_port = sender.local_addr().unwrap().port();
            (sender, sender_port)
        };
        let (responder, responder_port) = from();
        let (stranger, stranger_port) = from();
        assert_ne!(stranger_port, responder_port);
        stranger.send_to(&[0x84; 12], (Ipv4Addr::LOCALHOST, port)).unwrap();
        responder.send_to(&[0x84; 12], (Ipv4Addr::LOCALHOST, port)).unwrap();
        let (mut bytes, mut control) = ([0; 64], Control([0; 128]));
        let mut next = || {
            (0..50)
                .find_map(|_| match packet(&receiver, &mut bytes, &mut control.0, responder_port) {
                    Ok(reply) => Some(reply),
                    Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut | io::ErrorKind::Interrupted) => None,
                    Err(e) => panic!("{e}"),
                })
                .expect("the datagram never arrived")
        };
        assert!(next().is_none(), "a datagram from another port is not a reply");
        let reply = next().expect("the responder's datagram is a reply");
        assert_eq!((reply.source, reply.destination, reply.len), (Ipv4Addr::new(127, 0, 0, 2), Ipv4Addr::LOCALHOST, 12));
        assert_eq!(reply.link, if_nametoindex("lo").unwrap());
        assert!(accepted(reply.source, reply.destination, reply.link, &subnets().unwrap()));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_busy_off_port_socket_is_read_in_short_passes_that_stop_for_cancel_and_the_deadline() {
        let receiver = listener_on(0).unwrap();
        receiver.set_nonblocking(true).unwrap();
        let port = receiver.local_addr().unwrap().port();
        // Datagrams from a port that is not the responder's: each is read and ignored, as a busy link's traffic is.
        let stranger = UdpSocket::bind((Ipv4Addr::new(127, 0, 0, 3), 0)).unwrap();
        for _ in 0..3 * MOST_PER_PASS {
            stranger.send_to(&[0x84; 12], (Ipv4Addr::LOCALHOST, port)).unwrap();
        }
        let (mut bytes, mut control) = ([0; 64], Control([0; 128]));
        let later = Instant::now() + Duration::from_secs(60);
        let mut pass = |cancelled: &dyn Fn() -> bool, deadline: Instant| {
            drain(&receiver, (&mut bytes, &mut control.0), 9, &[], (&|| cancelled(), deadline), &mut |_, _| panic!("not a reply")).unwrap()
        };
        assert_eq!(pass(&|| true, later), 0, "a cancelled browse read on");
        assert_eq!(pass(&|| false, Instant::now()), 0, "a browse past its deadline read on");
        let asked = std::cell::Cell::new(0);
        let cancelled_after_five = || {
            asked.set(asked.get() + 1);
            asked.get() > 5
        };
        assert_eq!(pass(&cancelled_after_five, later), 5, "a cancel during the pass did not stop it");
        let read = pass(&|| false, later);
        assert!(read > 5 && read < 3 * MOST_PER_PASS - 5, "one pass read {read} datagrams: it is not capped");
        assert!(packet(&receiver, &mut bytes, &mut control.0, 9).is_ok(), "the capped pass left nothing for the next one");
    }
}
