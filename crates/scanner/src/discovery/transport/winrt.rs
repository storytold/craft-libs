//! mDNS on Windows through WinRT datagram sockets, one per active network adapter. A socket marked multicast-only
//! shares UDP port 5353 with the Windows DNS Client; where that port cannot be shared, a socket on a port of its own
//! asks for unicast replies instead (RFC 6762, section 5.4).

use std::net::Ipv4Addr;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

use windows::Foundation::TypedEventHandler;
use windows::Networking::Connectivity::NetworkInformation;
use windows::Networking::Sockets::{DatagramSocket, DatagramSocketMessageReceivedEventArgs};
use windows::Networking::{HostName, HostNameType};
use windows::Storage::Streams::DataWriter;
use windows::core::{GUID, HSTRING, Ref};

use super::onlink::{self, Subnet};

/// The interface type of a loopback adapter (IANA ifType 24, softwareLoopback).
const LOOPBACK: u32 = 24;
/// The largest reply read, as RFC 6762 section 17 allows for a multicast DNS message.
const LARGEST: usize = 9000;

/// One datagram as a socket received it.
#[derive(Debug)]
struct Datagram {
    link: u32,
    destination: Option<Ipv4Addr>,
    source: Option<Ipv4Addr>,
    port: u16,
    bytes: Vec<u8>,
}

/// A socket on one adapter, and whether it asks for unicast replies.
struct Link {
    socket: DatagramSocket,
    writer: DataWriter,
    unicast: bool,
}

impl Drop for Link {
    fn drop(&mut self) {
        let _ = self.socket.Close();
    }
}

pub(in super::super) fn exchange(questions: &[Vec<u8>], cancelled: &impl Fn() -> bool, receive: impl FnMut(u32, &[u8])) -> Result<(), String> {
    let (sender, replies) = mpsc::channel();
    let (links, subnets) = open(&sender).map_err(|e| format!("Windows could not browse network devices: {}", e.message()))?;
    drop(sender);
    if links.is_empty() {
        return Err("No active multicast interface.".into());
    }
    let send = || {
        let mut sent = false;
        for link in &links {
            for question in questions {
                sent |= post(link, question).is_ok();
            }
        }
        sent
    };
    collect(&replies, send, &subnets, cancelled, receive)
}

/// Sends one question; a socket on a port of its own asks for a unicast reply (the QU bit of the last question).
fn post(link: &Link, question: &[u8]) -> windows::core::Result<()> {
    let mut packet = question.to_vec();
    if link.unicast
        && let Some(at) = packet.len().checked_sub(2)
    {
        packet[at] |= 0x80;
    }
    link.writer.WriteBytes(&packet)?;
    link.writer.StoreAsync()?.join()?;
    Ok(())
}

/// One socket per active adapter with an IPv4 address, numbered from 1, and the subnets of each.
fn open(sender: &mpsc::Sender<Datagram>) -> windows::core::Result<(Vec<Link>, Vec<Subnet>)> {
    let group = HostName::CreateHostName(&HSTRING::from(onlink::GROUP.to_string()))?;
    let mut adapters: Vec<(GUID, windows::Networking::Connectivity::NetworkAdapter)> = Vec::new();
    let mut subnets = Vec::new();
    for name in NetworkInformation::GetHostNames()? {
        if name.Type()? != HostNameType::Ipv4 {
            continue;
        }
        let Ok(info) = name.IPInformation() else { continue };
        let Ok(adapter) = info.NetworkAdapter() else { continue };
        if adapter.IanaInterfaceType()? == LOOPBACK {
            continue;
        }
        let (Ok(address), Some(prefix)) = (name.CanonicalName()?.to_string().parse::<Ipv4Addr>(), info.PrefixLength().and_then(|p| p.Value()).ok())
        else {
            continue;
        };
        let id = adapter.NetworkAdapterId()?;
        let position = match adapters.iter().position(|(known, _)| *known == id) {
            Some(position) => position,
            None => {
                adapters.push((id, adapter));
                adapters.len() - 1
            }
        };
        subnets.push(Subnet { link: position as u32 + 1, address, prefix });
    }
    let mut links = Vec::new();
    for (position, (_, adapter)) in adapters.iter().enumerate() {
        // An adapter whose socket cannot be opened, such as one that went down, is left out.
        if let Ok(link) = bind(adapter, position as u32 + 1, &group, sender) {
            links.push(link);
        }
    }
    Ok((links, subnets))
}

fn bind(
    adapter: &windows::Networking::Connectivity::NetworkAdapter,
    link: u32,
    group: &HostName,
    sender: &mpsc::Sender<Datagram>,
) -> windows::core::Result<Link> {
    let listen = |shared: bool| -> windows::core::Result<DatagramSocket> {
        let socket = DatagramSocket::new()?;
        socket.Control()?.SetMulticastOnly(shared)?;
        let sender = sender.clone();
        socket.MessageReceived(&TypedEventHandler::new(move |_, args: Ref<DatagramSocketMessageReceivedEventArgs>| {
            let args = args.ok()?;
            let reader = args.GetDataReader()?;
            let length = reader.UnconsumedBufferLength()? as usize;
            if length > LARGEST {
                return Ok(());
            }
            let mut bytes = vec![0; length];
            reader.ReadBytes(&mut bytes)?;
            let address = |name: windows::core::Result<HostName>| name.and_then(|n| n.CanonicalName()).ok().and_then(|n| n.to_string().parse().ok());
            let port = args.RemotePort().ok().and_then(|p| p.to_string().parse().ok()).unwrap_or(0);
            let _ = sender.send(Datagram { link, destination: address(args.LocalAddress()), source: address(args.RemoteAddress()), port, bytes });
            Ok(())
        }))?;
        let service = if shared { "5353" } else { "" };
        socket.BindServiceNameAndAdapterAsync(&HSTRING::from(service), adapter)?.join()?;
        Ok(socket)
    };
    let (socket, unicast) = match listen(true) {
        Ok(socket) => {
            socket.JoinMulticastGroup(group)?;
            (socket, false)
        }
        Err(_) => (listen(false)?, true),
    };
    let stream = socket.GetOutputStreamAsync(group, &HSTRING::from("5353"))?.join()?;
    let writer = DataWriter::CreateDataWriter(&stream)?;
    Ok(Link { socket, writer, unicast })
}

/// Sends the questions now and again a second later, and hands on the replies discovery may read: mDNS responses
/// from port 5353 that come from the link they arrived on, at most 256 of them, for 1.7 seconds. `receive` also
/// gets an empty datagram every 120 ms, so discovery can act on time passing while the network is quiet.
fn collect(
    replies: &Receiver<Datagram>,
    mut send: impl FnMut() -> bool,
    subnets: &[Subnet],
    cancelled: &impl Fn() -> bool,
    mut receive: impl FnMut(u32, &[u8]),
) -> Result<(), String> {
    let start = Instant::now();
    let mut sent = false;
    let (mut next_send, mut next_beat) = (Duration::ZERO, Duration::ZERO);
    let mut received = 0;
    while !cancelled() && start.elapsed() < Duration::from_millis(1700) && received < 256 {
        if start.elapsed() >= next_send && next_send < Duration::from_millis(1500) {
            sent |= send();
            next_send += Duration::from_secs(1);
        }
        match replies.recv_timeout(Duration::from_millis(40)) {
            Ok(reply) => {
                let (Some(destination), Some(source)) = (reply.destination, reply.source) else { continue };
                let length = reply.bytes.len();
                if reply.port == 5353
                    && (12..=LARGEST).contains(&length)
                    && reply.bytes[2] & 0x80 != 0
                    && onlink::accepted(source, destination, reply.link, subnets)
                {
                    receive(reply.link, &reply.bytes);
                    received += 1;
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            // Every socket is closed: nothing more can arrive.
            Err(RecvTimeoutError::Disconnected) => break,
        }
        if start.elapsed() >= next_beat {
            receive(0, &[]);
            next_beat += Duration::from_millis(120);
        }
    }
    if !sent && !cancelled() {
        return Err("Could not send scanner discovery queries on any interface.".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    fn reply(link: u32, destination: [u8; 4], source: [u8; 4], first: u8) -> Datagram {
        let bytes = vec![first, 0, 0x84, 0, 0, 0, 0, 1, 0, 0, 0, 0];
        Datagram { link, destination: Some(destination.into()), source: Some(source.into()), port: 5353, bytes }
    }

    #[test]
    fn only_responses_from_the_receiving_link_reach_discovery() {
        let (sender, replies) = mpsc::channel();
        let home = Subnet { link: 1, address: Ipv4Addr::new(192, 168, 1, 20), prefix: 24 };
        for datagram in [
            reply(1, [224, 0, 0, 251], [203, 0, 113, 9], 1),
            reply(1, [192, 168, 1, 20], [192, 168, 1, 77], 2),
            reply(1, [192, 168, 1, 20], [203, 0, 113, 9], 3),
            reply(2, [192, 168, 1, 20], [192, 168, 1, 77], 4),
            Datagram { port: 53, ..reply(1, [224, 0, 0, 251], [192, 168, 1, 77], 5) },
            Datagram { bytes: vec![6, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0], ..reply(1, [224, 0, 0, 251], [192, 168, 1, 77], 6) },
        ] {
            sender.send(datagram).unwrap();
        }
        drop(sender);
        let mut received = Vec::<u8>::new();
        collect(&replies, || true, &[home], &|| false, |_, packet| received.extend(packet.first())).unwrap();
        // The group reply and the on-link unicast reply; not the routed one, one from another link's subnet, one
        // from another port, or a question.
        assert_eq!(received, [1, 2]);
    }

    #[test]
    fn the_questions_are_sent_twice_and_the_browse_ends_on_time_or_at_cancel() {
        let (_sender, replies) = mpsc::channel::<Datagram>();
        let sends = Cell::new(0);
        let beats = Cell::new(0);
        collect(
            &replies,
            || {
                sends.set(sends.get() + 1);
                true
            },
            &[],
            &|| false,
            |_, _| beats.set(beats.get() + 1),
        )
        .unwrap();
        assert_eq!(sends.get(), 2);
        // One beat per 120 ms of the browse's own clock: a quiet network still ends it, well inside 20 beats.
        assert!((1..20).contains(&beats.get()), "a quiet network still ends the browse");
        let asked = Cell::new(0);
        let cancelled = || {
            asked.set(asked.get() + 1);
            asked.get() > 3
        };
        let beats = Cell::new(0);
        collect(&replies, || true, &[], &cancelled, |_, _| beats.set(beats.get() + 1)).unwrap();
        assert_eq!(asked.get(), 4, "the browse stops on the first time cancel says yes");
        assert!(beats.get() < 15, "cancel ends the browse before its full time");
        assert!(collect(&replies, || false, &[], &|| false, |_, _| {}).is_err(), "no question left this computer");
    }
}
