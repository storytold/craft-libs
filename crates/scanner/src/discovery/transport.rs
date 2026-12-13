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
    let socket =
        UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 5353)).or_else(|_| UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))).map_err(|e| e.to_string())?;
    let _ = socket.join_multicast_v4(&multicast, &Ipv4Addr::UNSPECIFIED);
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
