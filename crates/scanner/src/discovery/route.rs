//! Ask the OS which interface would carry a new connection. Do not send a probe to the scanner.
//!
//! A query names no interface: the addresses checked here are private or link-local IPv4 and unique-local IPv6, which
//! need none. Link-local IPv6 needs a zone that a discovered address does not carry, so discovery offers no such
//! address and none reaches a query.
use std::net::SocketAddr;

// Only expose browsing where both a route lookup and TCP interface binding are available.
pub(super) type Lookup = fn(SocketAddr, std::time::Instant) -> Option<u32>;
#[cfg(any(target_os = "linux", target_os = "android"))]
pub(super) const LOOKUP: Option<Lookup> = Some(linux::output);
#[cfg(target_os = "macos")]
pub(super) const LOOKUP: Option<Lookup> = Some(output);
#[cfg(not(any(target_os = "linux", target_os = "android", target_os = "macos")))]
pub(super) const LOOKUP: Option<Lookup> = None;

#[cfg(any(target_os = "linux", target_os = "android"))]
mod linux {
    use super::SocketAddr;
    use nix::libc;
    use nix::sys::socket::{AddressFamily, MsgFlags, NetlinkAddr, SockFlag, SockProtocol, SockType, recvfrom, sendto, setsockopt, socket, sockopt};
    use std::os::fd::AsRawFd;

    // Linux rtnetlink route-get ABI. Request the matched route, not one resolved
    // next hop from a multipath route. The TCP protocol and port can affect policy routing.
    const FIB_MATCH: u32 = 0x2000;
    const RTA_IP_PROTO: u16 = 27;
    const RTA_DPORT: u16 = 29;
    const RTA_VIA: u16 = 18;
    const RTA_NH_ID: u16 = 30;
    const HEADER: usize = 16 + 12; // nlmsghdr and rtmsg

    fn attribute(message: &mut Vec<u8>, kind: u16, value: &[u8]) {
        message.extend(((4 + value.len()) as u16).to_ne_bytes());
        message.extend(kind.to_ne_bytes());
        message.extend(value);
        message.resize(message.len().next_multiple_of(4), 0);
    }

    fn request(address: SocketAddr) -> Vec<u8> {
        let mut query = vec![0; HEADER];
        query[4..6].copy_from_slice(&libc::RTM_GETROUTE.to_ne_bytes());
        query[6..8].copy_from_slice(&(libc::NLM_F_REQUEST as u16).to_ne_bytes());
        query[8..12].copy_from_slice(&1u32.to_ne_bytes());
        query[16] = if address.is_ipv4() { libc::AF_INET } else { libc::AF_INET6 } as u8;
        query[17] = if address.is_ipv4() { 32 } else { 128 };
        query[24..28].copy_from_slice(&FIB_MATCH.to_ne_bytes());
        match address.ip() {
            std::net::IpAddr::V4(ip) => attribute(&mut query, libc::RTA_DST, &ip.octets()),
            std::net::IpAddr::V6(ip) => attribute(&mut query, libc::RTA_DST, &ip.octets()),
        }
        attribute(&mut query, RTA_IP_PROTO, &[libc::IPPROTO_TCP as u8]);
        attribute(&mut query, RTA_DPORT, &address.port().to_be_bytes());
        let size = query.len() as u32;
        query[..4].copy_from_slice(&size.to_ne_bytes());
        query
    }

    fn interface(reply: &[u8], family: u8) -> Option<u32> {
        let mut attrs = reply.get(HEADER..)?;
        if u32::from_ne_bytes(reply[..4].try_into().ok()?) as usize != reply.len()
            || u16::from_ne_bytes(reply[4..6].try_into().ok()?) != libc::RTM_NEWROUTE
            || u16::from_ne_bytes(reply[6..8].try_into().ok()?) & libc::NLM_F_MULTI as u16 != 0
            || reply[8..12] != 1u32.to_ne_bytes()
            || reply[16] != family
            || reply[23] != libc::RTN_UNICAST
            // A resolved clone can hide alternate next hops if FIB_MATCH was ignored.
            || u32::from_ne_bytes(reply[24..28].try_into().ok()?) & libc::RTM_F_CLONED != 0
        {
            return None;
        }
        let mut link = None;
        while !attrs.is_empty() {
            let len = usize::from(u16::from_ne_bytes(attrs.get(..2)?.try_into().ok()?));
            // The upper two bits of an attribute type are flags.
            let kind = u16::from_ne_bytes(attrs.get(2..4)?.try_into().ok()?) & 0x3fff;
            let value = attrs.get(4..len)?;
            match kind {
                libc::RTA_OIF if link.is_none() => link = Some(u32::from_ne_bytes(value.try_into().ok()?)),
                libc::RTA_OIF | libc::RTA_MULTIPATH | libc::RTA_GATEWAY | RTA_VIA | RTA_NH_ID => return None,
                _ => {}
            }
            attrs = attrs.get(len.next_multiple_of(4)..)?;
        }
        link.filter(|&index| index != 0)
    }

    pub(in crate::discovery) fn output(address: SocketAddr, deadline: std::time::Instant) -> Option<u32> {
        let fd = socket(AddressFamily::Netlink, SockType::Raw, SockFlag::SOCK_CLOEXEC, SockProtocol::NetlinkRoute).ok()?;
        let micros = deadline.saturating_duration_since(std::time::Instant::now()).as_micros().min(100_000);
        // A zero socket timeout means wait forever.
        if micros == 0 {
            return None;
        }
        setsockopt(&fd, sockopt::ReceiveTimeout, &nix::sys::time::TimeVal::new(0, micros as _)).ok()?;
        let query = request(address);
        sendto(fd.as_raw_fd(), &query, &NetlinkAddr::new(0, 0), MsgFlags::MSG_DONTWAIT).ok()?;
        let mut buf = [0; 4096];
        let (len, sender) = recvfrom::<NetlinkAddr>(fd.as_raw_fd(), &mut buf).ok()?;
        if sender?.pid() != 0 || len == buf.len() {
            return None;
        }
        interface(&buf[..len], query[16])
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn route_selection_needs_one_direct_unicast_interface() {
            // Synthetic rtnetlink replies for both address families.
            for family in [libc::AF_INET as u8, libc::AF_INET6 as u8] {
                let mut reply = vec![0; HEADER];
                reply[4..6].copy_from_slice(&libc::RTM_NEWROUTE.to_ne_bytes());
                reply[8..12].copy_from_slice(&1u32.to_ne_bytes());
                reply[16] = family;
                reply[23] = libc::RTN_UNICAST;
                attribute(&mut reply, libc::RTA_OIF, &7u32.to_ne_bytes());
                let check = |mut data: Vec<u8>| {
                    let size = data.len() as u32;
                    data[..4].copy_from_slice(&size.to_ne_bytes());
                    interface(&data, family)
                };
                assert_eq!(check(reply.clone()), Some(7));
                assert!(check(reply[..HEADER + 1].to_vec()).is_none());
                let mut clone = reply.clone();
                clone[24..28].copy_from_slice(&libc::RTM_F_CLONED.to_ne_bytes());
                assert_eq!(check(clone), None);
                for kind in [libc::RTA_MULTIPATH, libc::RTA_GATEWAY, libc::RTA_OIF, RTA_NH_ID] {
                    let mut indirect = reply.clone();
                    attribute(&mut indirect, kind, &8u32.to_ne_bytes());
                    assert_eq!(check(indirect), None);
                }
                reply[23] = libc::RTN_LOCAL;
                assert_eq!(check(reply), None);
            }
        }
    }
}

#[cfg(target_os = "macos")]
pub(super) fn output(address: SocketAddr, deadline: std::time::Instant) -> Option<u32> {
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};
    // The system route utility queries the routing socket. Only a numeric IP is
    // passed, without a shell or reverse lookup. A missing or slow utility fails closed.
    let deadline = deadline.min(Instant::now() + Duration::from_millis(100));
    if Instant::now() >= deadline {
        return None;
    }
    let mut child = Command::new("/sbin/route")
        .args(["-n", "get", if address.is_ipv4() { "-inet" } else { "-inet6" }])
        .arg(address.ip().to_string())
        .env_clear()
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()
        .ok()?;
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(2).min(deadline.saturating_duration_since(Instant::now())))
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
    let result = child.wait_with_output().ok()?;
    if !result.status.success() {
        return None;
    }
    nix::net::if_::if_nametoindex(route_name(std::str::from_utf8(&result.stdout).ok()?)?).ok()
}

#[cfg(any(test, target_os = "macos"))]
fn route_name(reply: &str) -> Option<&str> {
    let mut names = reply.lines().filter_map(|line| line.trim().strip_prefix("interface:").map(str::trim));
    let name = names.next()?;
    let flags = reply.lines().find_map(|line| line.trim().strip_prefix("flags:"))?.trim().strip_prefix('<')?.strip_suffix('>')?;
    if name.is_empty()
        || names.next().is_some()
        || !flags.split(',').any(|flag| flag == "UP")
        || flags.split(',').any(|flag| matches!(flag, "GATEWAY" | "REJECT" | "BLACKHOLE" | "MPATH" | "LOCAL"))
    {
        return None;
    }
    Some(name)
}

#[cfg(test)]
#[test]
fn route_selection_rejects_unreadable_or_indirect_bsd_routes() {
    assert_eq!(route_name(" interface: en0\n flags: <UP,HOST,DONE>"), Some("en0"));
    assert_eq!(route_name(" interface: en0\n flags: <UP,GATEWAY>"), None);
    assert_eq!(route_name(" interface: en0\n interface: tun0\n flags: <UP>"), None);
    assert_eq!(route_name(" interface: en0"), None);
}
