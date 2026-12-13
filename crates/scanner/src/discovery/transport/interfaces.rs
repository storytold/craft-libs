use std::collections::BTreeSet;
use std::io::{self, IoSliceMut};
use std::net::{Ipv4Addr, UdpSocket};
use std::os::fd::AsRawFd;
use std::time::{Duration, Instant};

use nix::ifaddrs::getifaddrs;
use nix::net::if_::{InterfaceFlags, if_nametoindex};
use nix::sys::socket::{AddressFamily, ControlMessageOwned, MsgFlags, SockFlag, SockType, SockaddrIn, bind, recvmsg, setsockopt, socket, sockopt};

use super::onlink::{GROUP, Subnet, accepted};

/// Room for the packet-information control messages, aligned for `cmsghdr`.
#[repr(C, align(16))]
struct Control([u8; 128]);
const _: () = assert!(align_of::<Control>() >= align_of::<nix::libc::cmsghdr>());

/// A datagram from source port 5353: its receiving interface, source, destination and length.
struct Reply {
    link: u32,
    source: Ipv4Addr,
    destination: Ipv4Addr,
    len: usize,
}

fn listener() -> io::Result<UdpSocket> {
    #[cfg(target_vendor = "apple")]
    let flags = SockFlag::empty();
    #[cfg(not(target_vendor = "apple"))]
    let flags = SockFlag::SOCK_CLOEXEC;
    let fd = socket(AddressFamily::Inet, SockType::Datagram, flags, None)?;
    #[cfg(target_vendor = "apple")]
    rustix::io::fcntl_setfd(&fd, rustix::io::FdFlags::CLOEXEC)?;
    setsockopt(&fd, sockopt::ReuseAddr, &true)?;
    bind(fd.as_raw_fd(), &SockaddrIn::new(0, 0, 0, 0, 5353)).or_else(|_| bind(fd.as_raw_fd(), &SockaddrIn::new(0, 0, 0, 0, 0)))?;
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

fn packet(socket: &UdpSocket, bytes: &mut [u8], control: &mut [u8]) -> io::Result<Option<Reply>> {
    let mut data = [IoSliceMut::new(bytes)];
    let msg = recvmsg::<SockaddrIn>(socket.as_raw_fd(), &mut data, Some(control), MsgFlags::empty())?;
    let Some(source) = msg.address.filter(|a| a.port() == 5353) else { return Ok(None) };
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

/// The IPv4 subnets of each multicast interface, by interface index.
fn subnets() -> io::Result<Vec<Subnet>> {
    let mut out = Vec::new();
    for adapter in getifaddrs()? {
        let ipv4 = |a: Option<nix::sys::socket::SockaddrStorage>| a.and_then(|a| a.as_sockaddr_in().map(SockaddrIn::ip));
        if let (Some(address), Some(mask)) = (ipv4(adapter.address), ipv4(adapter.netmask))
            && let Ok(link) = if_nametoindex(adapter.interface_name.as_str())
        {
            out.push(Subnet { link, address, prefix: u8::try_from(u32::from(mask).leading_ones()).unwrap_or(32) });
        }
    }
    Ok(out)
}

pub(in crate::discovery) fn exchange(
    questions: &[Vec<u8>],
    cancelled: &impl Fn() -> bool,
    mut receive: impl FnMut(u32, &[u8]),
) -> Result<(), String> {
    let socket = listener().map_err(|e| e.to_string())?;
    let mut interfaces = BTreeSet::new();
    let flags = InterfaceFlags::IFF_UP | InterfaceFlags::IFF_MULTICAST;
    for adapter in getifaddrs().map_err(|e| e.to_string())? {
        if adapter.flags.contains(flags)
            && !adapter.flags.contains(InterfaceFlags::IFF_LOOPBACK)
            && let Some(ip) = adapter.address.and_then(|a| a.as_sockaddr_in().map(SockaddrIn::ip))
            && !interfaces.contains(&ip)
            && socket.join_multicast_v4(&GROUP, &ip).is_ok()
        {
            interfaces.insert(ip);
        }
    }
    let send = || {
        let mut sent = false;
        for ip in &interfaces {
            if rustix::net::sockopt::set_ip_multicast_if(&socket, ip).is_ok() {
                for question in questions {
                    sent |= socket.send_to(question, (GROUP, 5353)).is_ok();
                }
            }
        }
        sent
    };
    let subnets = subnets().map_err(|e| e.to_string())?;
    if !send() {
        return Err("No active multicast interface could browse for scanners.".into());
    }
    let start = Instant::now();
    let mut repeated = false;
    let mut bytes = [0; 9000];
    let mut control = Control([0; 128]);
    while !cancelled() && start.elapsed() < Duration::from_millis(1700) {
        if !repeated && start.elapsed() >= Duration::from_secs(1) {
            send();
            repeated = true;
        }
        match packet(&socket, &mut bytes, &mut control.0) {
            Ok(Some(reply)) if accepted(reply.source, reply.destination, reply.link, &subnets) => receive(reply.link, &bytes[..reply.len]),
            Ok(_) => {}
            Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut) => receive(0, &[]),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e.to_string()),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn multicast_descriptor_closes_on_exec() {
        let socket = listener().unwrap();
        assert!(rustix::io::fcntl_getfd(&socket).unwrap().contains(rustix::io::FdFlags::CLOEXEC));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_unicast_reply_reports_its_real_source_destination_and_link() {
        let receiver = listener().unwrap();
        let port = receiver.local_addr().unwrap().port();
        // A responder on another loopback address, from port 5353 shared as mDNS sockets share it.
        let sender = socket(AddressFamily::Inet, SockType::Datagram, SockFlag::SOCK_CLOEXEC, None).unwrap();
        setsockopt(&sender, sockopt::ReuseAddr, &true).unwrap();
        bind(sender.as_raw_fd(), &SockaddrIn::new(127, 0, 0, 2, 5353)).unwrap();
        UdpSocket::from(sender).send_to(&[0x84; 12], (Ipv4Addr::LOCALHOST, port)).unwrap();
        let (mut bytes, mut control) = ([0; 64], Control([0; 128]));
        let reply = (0..50)
            .find_map(|_| match packet(&receiver, &mut bytes, &mut control.0) {
                Ok(reply) => reply,
                Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut | io::ErrorKind::Interrupted) => None,
                Err(e) => panic!("{e}"),
            })
            .expect("the datagram never arrived");
        assert_eq!((reply.source, reply.destination, reply.len), (Ipv4Addr::new(127, 0, 0, 2), Ipv4Addr::LOCALHOST, 12));
        assert_eq!(reply.link, if_nametoindex("lo").unwrap());
        assert!(accepted(reply.source, reply.destination, reply.link, &subnets().unwrap()));
    }
}
