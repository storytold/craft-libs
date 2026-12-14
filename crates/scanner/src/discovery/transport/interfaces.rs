use std::collections::BTreeSet;
use std::io::{self, IoSliceMut};
use std::net::{Ipv4Addr, UdpSocket};
use std::os::fd::AsRawFd;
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
    #[cfg(any(target_os = "android", target_os = "linux", target_vendor = "apple", target_os = "netbsd"))]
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
            #[cfg(any(target_os = "android", target_os = "linux", target_vendor = "apple", target_os = "netbsd"))]
            ControlMessageOwned::Ipv4PacketInfo(info) => {
                link = Some(info.ipi_ifindex as u32);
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
    shared: BTreeSet<Ipv4Addr>,
    unicast: BTreeSet<Ipv4Addr>,
}

fn routes(candidates: impl IntoIterator<Item = Ipv4Addr>, mut join: impl FnMut(&Ipv4Addr) -> bool) -> Routes {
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
    let link_of = |ip: &Ipv4Addr| candidates.iter().find(|(known, _)| known == ip).map_or(0, |(_, link)| *link);
    let joined = self::routes(candidates.iter().map(|(ip, _)| *ip), |ip| socket.join_multicast_v4(&GROUP, ip).is_ok());
    // Interfaces that could not join need a socket off the mDNS port, whose queries are answered by unicast. The
    // shared listener is one when it already fell back to a port the system picked.
    let shared_on_mdns = socket.local_addr().map_err(|e| e.to_string())?.port() == MDNS_PORT;
    let unicast =
        (shared_on_mdns && !joined.unicast.is_empty()).then(|| listener_on(0).and_then(|s| s.set_nonblocking(true).map(|()| s)).ok()).flatten();
    let send = || {
        let mut sent = Posted::new();
        let ways = joined.shared.iter().map(|ip| (&socket, ip)).chain(joined.unicast.iter().filter_map(|ip| {
            let from = if shared_on_mdns { unicast.as_ref()? } else { &socket };
            Some((from, ip))
        }));
        for (from, ip) in ways {
            if rustix::net::sockopt::set_ip_multicast_if(from, ip).is_ok() {
                for (place, question) in questions.iter().enumerate() {
                    if from.send_to(question, (GROUP, MDNS_PORT)).is_ok() {
                        sent.insert((link_of(ip), place));
                    }
                }
            }
        }
        sent
    };
    let subnets = subnets().map_err(|e| e.to_string())?;
    routes(subnets.clone(), candidates.iter().map(|(_, link)| *link).collect());
    let mut sent = Sent::new();
    record(&mut sent, send(), true);
    let start = Instant::now();
    let deadline = start + Duration::from_millis(1700);
    let mut repeated = false;
    let mut bytes = [0; 9000];
    let mut control = Control([0; 128]);
    while !cancelled() && Instant::now() < deadline {
        if !repeated && start.elapsed() >= Duration::from_secs(1) {
            record(&mut sent, send(), false);
            repeated = true;
        }
        match packet(&socket, &mut bytes, &mut control.0, MDNS_PORT) {
            Ok(Some(reply)) if accepted(reply.source, reply.destination, reply.link, &subnets) => receive(reply.link, &bytes[..reply.len]),
            Ok(_) => {}
            Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut) => receive(0, &[]),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e.to_string()),
        }
        // Unicast replies on the interfaces that could not join; this socket does not block.
        if let Some(unicast) = &unicast {
            drain(unicast, (&mut bytes, &mut control.0), MDNS_PORT, &subnets, (cancelled, deadline), &mut receive);
        }
    }
    if sent.is_empty() && !cancelled() {
        return Err("No active multicast interface could browse for scanners.".into());
    }
    Ok(sent)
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
) -> usize {
    let mut read = 0;
    while read < MOST_PER_PASS && !cancelled() && Instant::now() < deadline {
        let Ok(reply) = packet(socket, bytes, control, peer_port) else { break };
        read += 1;
        if let Some(reply) = reply.filter(|r| accepted(r.source, r.destination, r.link, subnets)) {
            receive(reply.link, &bytes[..reply.len]);
        }
    }
    read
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
    fn an_interface_that_cannot_join_the_group_is_still_queried_for_unicast_replies() {
        let (home, lab) = (Ipv4Addr::new(192, 168, 1, 20), Ipv4Addr::new(10, 0, 0, 5));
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
            drain(&receiver, (&mut bytes, &mut control.0), 9, &[], (&|| cancelled(), deadline), &mut |_, _| panic!("not a reply"))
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
