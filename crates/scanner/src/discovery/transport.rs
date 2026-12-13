#[cfg(windows)]
mod winrt;

#[cfg(windows)]
pub(super) use winrt::exchange;

#[cfg(not(any(
    windows,
    target_os = "linux",
    target_os = "android",
    target_vendor = "apple",
    target_os = "netbsd",
    target_os = "freebsd",
    target_os = "openbsd",
    target_os = "dragonfly"
)))]
pub(super) fn exchange(questions: &[Vec<u8>], cancelled: &impl Fn() -> bool, mut receive: impl FnMut(u32, &[u8])) -> Result<(), String> {
    use std::net::{Ipv4Addr, UdpSocket};
    use std::time::{Duration, Instant};
    let multicast = Ipv4Addr::new(224, 0, 0, 251);
    let socket = query_socket(
        |port| UdpSocket::bind((Ipv4Addr::UNSPECIFIED, port)),
        |socket: &UdpSocket| socket.join_multicast_v4(&multicast, &Ipv4Addr::UNSPECIFIED),
    )
    .map_err(|e| e.to_string())?;
    socket.set_multicast_ttl_v4(255).map_err(|e| e.to_string())?;
    socket.set_read_timeout(Some(Duration::from_millis(100))).map_err(|e| e.to_string())?;
    let send = || -> std::io::Result<()> {
        for question in questions {
            socket.send_to(question, (multicast, 5353))?;
        }
        Ok(())
    };
    send().map_err(|e| e.to_string())?;
    let start = Instant::now();
    let mut repeated = false;
    let mut buffer = [0u8; 9000];
    while !cancelled() && start.elapsed() < Duration::from_millis(1700) {
        if !repeated && start.elapsed() >= Duration::from_millis(1000) {
            send().map_err(|e| e.to_string())?;
            repeated = true;
        }
        match socket.recv_from(&mut buffer) {
            // std's UdpSocket reports neither a reply's destination nor its receiving interface, so the
            // on-link check is not possible here: read only replies from local addresses instead.
            Ok((n, peer)) if peer.port() == 5353 && super::usable(&peer.ip()) => receive(0, &buffer[..n]),
            Ok(_) => {}
            Err(e) if matches!(e.kind(), std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock) => receive(0, &[]),
            Err(e) => return Err(e.to_string()),
        }
    }
    Ok(())
}

#[cfg(any(
    target_os = "linux",
    target_os = "android",
    target_vendor = "apple",
    target_os = "netbsd",
    target_os = "freebsd",
    target_os = "openbsd",
    target_os = "dragonfly"
))]
mod interfaces;

#[cfg(any(
    windows,
    target_os = "linux",
    target_os = "android",
    target_vendor = "apple",
    target_os = "netbsd",
    target_os = "freebsd",
    target_os = "openbsd",
    target_os = "dragonfly"
))]
mod onlink;

#[cfg(any(
    target_os = "linux",
    target_os = "android",
    target_vendor = "apple",
    target_os = "netbsd",
    target_os = "freebsd",
    target_os = "openbsd",
    target_os = "dragonfly"
))]
pub(super) use interfaces::exchange;

/// The socket the fallback browse queries from: port 5353 when it is free and the multicast group can be joined
/// there, since replies to a query from 5353 go to the group; otherwise a port the system picks, whose one-shot
/// queries responders answer by unicast (RFC 6762 §5.1), so a failed join cannot pass for an empty network.
#[cfg(any(
    test,
    not(any(
        windows,
        target_os = "linux",
        target_os = "android",
        target_vendor = "apple",
        target_os = "netbsd",
        target_os = "freebsd",
        target_os = "openbsd",
        target_os = "dragonfly"
    ))
))]
fn query_socket<S>(bind: impl Fn(u16) -> std::io::Result<S>, join: impl Fn(&S) -> std::io::Result<()>) -> std::io::Result<S> {
    if let Ok(socket) = bind(5353)
        && join(&socket).is_ok()
    {
        return Ok(socket);
    }
    let socket = bind(0)?;
    // Unicast replies need no group; joining only adds the multicast ones.
    let _ = join(&socket);
    Ok(socket)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_browse_that_cannot_join_the_group_on_the_mdns_port_queries_from_another_port() {
        use std::io::{Error, ErrorKind};
        let bind = |port: u16| Ok(port);
        let refuse = |_: &u16| Err(Error::new(ErrorKind::AddrNotAvailable, "no multicast"));
        assert_eq!(query_socket(bind, |_| Ok(())).unwrap(), 5353, "the multicast listener stays when the join works");
        assert_eq!(query_socket(bind, refuse).unwrap(), 0, "a socket on 5353 outside the group would hear no reply");
        let taken = |port: u16| if port == 5353 { Err(Error::new(ErrorKind::AddrInUse, "taken")) } else { Ok(port) };
        assert_eq!(query_socket(taken, |_| Ok(())).unwrap(), 0);
        assert!(query_socket(|_| Err::<u16, _>(Error::new(ErrorKind::PermissionDenied, "no sockets")), |_| Ok(())).is_err());
    }
}
