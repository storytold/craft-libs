//! mDNS on Windows through WinRT datagram sockets, one per active network adapter. A socket marked multicast-only
//! shares UDP port 5353 with the Windows DNS Client; where that port cannot be shared, a socket on a port of its own
//! asks for unicast replies instead (RFC 6762, section 5.4).

use std::net::Ipv4Addr;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use windows::Foundation::TypedEventHandler;
use windows::Networking::Connectivity::NetworkInformation;
use windows::Networking::Sockets::{DatagramSocket, DatagramSocketMessageReceivedEventArgs};
use windows::Networking::{HostName, HostNameType};
use windows::Storage::Streams::DataWriter;
use windows::core::{GUID, HSTRING, Ref};
use windows_future::AsyncStatus;

use super::Sent;
use super::onlink::{self, Subnet};
type Posted = std::collections::BTreeMap<(u32, usize), Instant>;

/// The interface type of a loopback adapter (IANA ifType 24, softwareLoopback).
const LOOPBACK: u32 = 24;
/// The largest reply read, as RFC 6762 section 17 allows for a multicast DNS message.
const LARGEST: usize = 9000;
/// The most datagrams waiting for discovery to read them.
const QUEUED: usize = 256;
/// How long one exchange lasts, from before its sockets are opened: replies are read until then.
const EXCHANGE: Duration = Duration::from_millis(1700);

/// One datagram as a socket received it.
#[derive(Debug)]
struct Datagram {
    link: u32,
    destination: Option<Ipv4Addr>,
    source: Option<Ipv4Addr>,
    port: u16,
    bytes: Vec<u8>,
}

/// A socket on one adapter, its link number, and whether it asks for unicast replies.
struct Link {
    socket: DatagramSocket,
    writer: DataWriter,
    number: u32,
    unicast: bool,
}

impl Drop for Link {
    fn drop(&mut self) {
        let _ = self.socket.Close();
    }
}

/// Send the questions on every active adapter and hand on the replies. `routes` gets the links' subnets as this
/// exchange found them, before any reply.
pub(in super::super) fn exchange(
    questions: &[Vec<u8>],
    cancelled: &impl Fn() -> bool,
    routes: impl FnOnce(Vec<Subnet>, std::collections::BTreeSet<u32>),
    receive: impl FnMut(u32, &[u8]),
) -> Result<Sent, String> {
    // The exchange's clock starts before its sockets are opened, so a bind or a send that does not finish is bounded too.
    let start = Instant::now();
    let over = || cancelled() || start.elapsed() >= EXCHANGE;
    // Bounded, so a flood of datagrams cannot grow memory while the browse runs to its deadline: past the bound, the
    // sockets drop what arrives until discovery catches up.
    let (sender, replies) = mpsc::sync_channel(QUEUED);
    let (links, subnets) = open(&sender, &over, routes).map_err(|e| format!("Windows could not browse network devices: {}", e.message()))?;
    drop(sender);
    // A cancel during setup ends the exchange as one during the replies does: with nothing sent, and no error.
    if cancelled() {
        return Ok(Sent::new());
    }
    if links.is_empty() {
        // A numbered candidate whose bind failed can still answer next round.
        return if subnets.is_empty() { Err("No active multicast interface.".into()) } else { Ok(Sent::new()) };
    }
    let send = || {
        let mut sent = Posted::new();
        for link in &links {
            for (place, question) in questions.iter().enumerate() {
                if post(link, question, &over).is_ok() {
                    sent.entry((link.number, place)).or_insert_with(Instant::now);
                }
            }
        }
        sent
    };
    collect(&replies, send, &subnets, start, cancelled, receive)
}

/// Wait for a pending socket operation, polling its `status`, and give its `results` once it ends. If `over` says the
/// browse ended first (cancelled, or past its deadline), the operation is cancelled (`cancel`) and the wait ends at
/// once, however long the operation would have taken.
fn settle<T>(
    status: impl Fn() -> windows::core::Result<AsyncStatus>,
    over: &impl Fn() -> bool,
    cancel: impl FnOnce(),
    results: impl FnOnce() -> windows::core::Result<T>,
) -> windows::core::Result<T> {
    while status()? == AsyncStatus::Started {
        if over() {
            cancel();
            return Err(windows::core::Error::new(windows::Win32::Foundation::E_ABORT, "The browse ended before the network operation finished."));
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    results()
}

/// Sends one question; a socket on a port of its own asks for a unicast reply (the QU bit of the last question).
fn post(link: &Link, question: &[u8], over: &impl Fn() -> bool) -> windows::core::Result<()> {
    let mut packet = question.to_vec();
    if link.unicast
        && let Some(at) = packet.len().checked_sub(2)
    {
        packet[at] |= 0x80;
    }
    link.writer.WriteBytes(&packet)?;
    let store = link.writer.StoreAsync()?;
    settle(
        || store.Status(),
        over,
        || {
            let _ = store.Cancel();
        },
        || store.GetResults(),
    )?;
    Ok(())
}

/// One socket per active adapter with an IPv4 address, numbered by [`number_round`], and the subnets of each.
fn open(
    sender: &mpsc::SyncSender<Datagram>,
    over: &impl Fn() -> bool,
    routes: impl FnOnce(Vec<Subnet>, std::collections::BTreeSet<u32>),
) -> windows::core::Result<(Vec<Link>, Vec<Subnet>)> {
    let group = HostName::CreateHostName(&HSTRING::from(onlink::GROUP.to_string()))?;
    let (adapters, subnets) = numbered()?;
    let links = open_candidates(&adapters, &subnets, routes, over, |adapter, number| bind(adapter, number, &group, sender, over).ok());
    Ok((links, subnets))
}

/// Numbering already excludes loopback. Report every eligible link even if
/// its socket cannot open or setup runs out of time before reaching it.
fn open_candidates<A, T>(
    adapters: &[(Option<u32>, A)],
    subnets: &[Subnet],
    routes: impl FnOnce(Vec<Subnet>, std::collections::BTreeSet<u32>),
    over: &impl Fn() -> bool,
    mut connect: impl FnMut(&A, u32) -> Option<T>,
) -> Vec<T> {
    routes(subnets.to_vec(), adapters.iter().filter_map(|(number, _)| *number).collect());
    adapters.iter().take_while(|_| !over()).filter_map(|(number, adapter)| connect(adapter, (*number)?)).collect()
}

/// The links' IPv4 subnets, numbered as the browse numbers its links; none when Windows cannot list them.
pub(in crate::discovery) fn subnets_by_link() -> Vec<Subnet> {
    numbered().map(|(.., subnets)| subnets).unwrap_or_default()
}

type Adapter = windows::Networking::Connectivity::NetworkAdapter;

/// The active adapters with an IPv4 address, each with its link number (`None` past [`MOST_ADAPTERS`]), and the
/// numbered links' subnets.
type Numbered = (Vec<(Option<u32>, Adapter)>, Vec<Subnet>);

fn numbered() -> windows::core::Result<Numbered> {
    let mut adapters: Vec<(GUID, Adapter)> = Vec::new();
    let mut addresses = Vec::new();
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
        if !adapters.iter().any(|(known, _)| *known == id) {
            adapters.push((id, adapter));
        }
        addresses.push((id, address, prefix));
    }
    let ids = adapters.iter().map(|(id, _)| *id).collect::<Vec<_>>();
    let numbers = number_round(&mut KNOWN.lock().unwrap_or_else(PoisonError::into_inner), &ids);
    let number = |id: GUID| ids.iter().position(|known| *known == id).and_then(|place| numbers[place]);
    let subnets = addresses.into_iter().filter_map(|(id, address, prefix)| Some(Subnet { link: number(id)?, address, prefix })).collect();
    Ok((adapters.into_iter().map(|(id, adapter)| (number(id), adapter)).collect(), subnets))
}

/// The adapters seen in this process, each numbered by its place here from 1. A number stays with its adapter for
/// the process's life and is never given to another, so the records a browse keeps for one link are never matched
/// against replies on another adapter that a later round, without the first, would have numbered the same.
static KNOWN: Mutex<Vec<GUID>> = Mutex::new(Vec::new());
/// The most adapters numbered; one more is left out of discovery rather than given a number already used.
const MOST_ADAPTERS: usize = 1024;

/// The link number of each adapter in `round`, given the first time an adapter is seen; `None` for one past
/// [`MOST_ADAPTERS`].
fn number_round(known: &mut Vec<GUID>, round: &[GUID]) -> Vec<Option<u32>> {
    round
        .iter()
        .map(|id| {
            let place = match known.iter().position(|seen| seen == id) {
                Some(place) => place,
                None if known.len() < MOST_ADAPTERS => {
                    known.push(*id);
                    known.len() - 1
                }
                None => return None,
            };
            Some(place as u32 + 1)
        })
        .collect()
}

/// The adapter's socket: the shared one on the mDNS port when it both binds and joins the group, which is one attempt;
/// if either step fails, the shared socket is closed and a unicast socket on a port the system picks is tried. Its
/// one-shot queries are answered by unicast, so it needs no group membership. `true` marks the unicast socket.
fn shared_or_unicast<S>(
    listen: impl Fn(bool) -> windows::core::Result<S>,
    join: impl Fn(&S) -> windows::core::Result<()>,
    close: impl Fn(&S),
) -> windows::core::Result<(S, bool)> {
    let shared = listen(true).and_then(|socket| match join(&socket) {
        Ok(()) => Ok(socket),
        Err(error) => {
            close(&socket);
            Err(error)
        }
    });
    match shared {
        Ok(socket) => Ok((socket, false)),
        Err(_) => Ok((listen(false)?, true)),
    }
}

fn bind(
    adapter: &windows::Networking::Connectivity::NetworkAdapter,
    link: u32,
    group: &HostName,
    sender: &mpsc::SyncSender<Datagram>,
    over: &impl Fn() -> bool,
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
            let _ = sender.try_send(Datagram { link, destination: address(args.LocalAddress()), source: address(args.RemoteAddress()), port, bytes });
            Ok(())
        }))?;
        let service = if shared { "5353" } else { "" };
        let binding = socket.BindServiceNameAndAdapterAsync(&HSTRING::from(service), adapter)?;
        // A bind the browse outlives is cancelled, and its socket closed as it is dropped.
        if let Err(error) = settle(
            || binding.Status(),
            over,
            || {
                let _ = binding.Cancel();
            },
            || binding.GetResults(),
        ) {
            let _ = socket.Close();
            return Err(error);
        }
        Ok(socket)
    };
    let (socket, unicast) = shared_or_unicast(
        listen,
        |socket| socket.JoinMulticastGroup(group),
        |socket| {
            let _ = socket.Close();
        },
    )?;
    let opening = socket.GetOutputStreamAsync(group, &HSTRING::from("5353"))?;
    let stream = match settle(
        || opening.Status(),
        over,
        || {
            let _ = opening.Cancel();
        },
        || opening.GetResults(),
    ) {
        Ok(stream) => stream,
        Err(error) => {
            let _ = socket.Close();
            return Err(error);
        }
    };
    let writer = DataWriter::CreateDataWriter(&stream)?;
    Ok(Link { socket, writer, number: link, unicast })
}

/// Sends the questions now and again a second later, and hands on the replies discovery may read: mDNS responses
/// from port 5353 that come from the link they arrived on, until 1.7 seconds after `start` however many arrive. `receive` also gets
/// an empty datagram every 120 ms, so discovery can act on time passing while the network is quiet. `send` says
/// what each send got out; the questions sent in either are the exchange's answer.
fn collect(
    replies: &Receiver<Datagram>,
    mut send: impl FnMut() -> Posted,
    subnets: &[Subnet],
    start: Instant,
    cancelled: &impl Fn() -> bool,
    mut receive: impl FnMut(u32, &[u8]),
) -> Result<Sent, String> {
    let mut sent = Posted::new();
    let (mut next_send, mut next_beat) = (Duration::ZERO, Duration::ZERO);
    while !cancelled() && start.elapsed() < EXCHANGE {
        if start.elapsed() >= next_send && next_send < Duration::from_millis(1500) {
            for (question, at) in send() {
                sent.entry(question).or_insert(at);
            }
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
    // Setup can use the whole exchange even with a socket open. If no send
    // was attempted, leave the questions uncovered for the next browse round.
    if sent.is_empty() && !next_send.is_zero() && !cancelled() {
        return Err("Could not send scanner discovery queries on any interface.".into());
    }
    Ok(response_windows(sent, Instant::now().min(start + EXCHANGE)))
}

fn response_windows(sent: Posted, end: Instant) -> Sent {
    sent.into_iter().map(|(key, at)| (key, end.saturating_duration_since(at) >= Duration::from_secs(1))).collect()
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
    fn an_adapter_keeps_its_link_number_when_another_leaves_and_none_is_reused() {
        let [a, b, c] = [1, 2, 3].map(GUID::from_u128);
        let mut known = Vec::new();
        assert_eq!(number_round(&mut known, &[a, b]), [Some(1), Some(2)]);
        // A is gone in the next round: B keeps its number, and A's is given to no one.
        assert_eq!(number_round(&mut known, &[b]), [Some(2)]);
        assert_eq!(number_round(&mut known, &[c, b]), [Some(3), Some(2)]);
        // Past the bound a new adapter gets no number, rather than one already used.
        let mut full = (0..MOST_ADAPTERS as u128).map(|n| GUID::from_u128(n + 10)).collect::<Vec<_>>();
        assert_eq!(number_round(&mut full, &[a, GUID::from_u128(10)]), [None, Some(1)]);
    }

    #[test]
    fn service_queries_retry_adapters_whose_sockets_failed_to_open() {
        use crate::discovery::{PTR, SERVICES, browse_with, dns};
        let subnets = [1, 2].map(|link| Subnet { link, address: Ipv4Addr::new(192, 168, link as u8, 1), prefix: 24 });
        for (first, recovers) in [(Some(1), true), (None, true), (None, false)] {
            let mut rounds = 0;
            let result = browse_with(
                subnets.to_vec(),
                &|| false,
                |_| {},
                |questions, routes, _| {
                    rounds += 1;
                    assert!(questions.contains(&dns::question(SERVICES[0], PTR).unwrap()));
                    let links = open_candidates(&[(Some(1), ()), (Some(2), ()), (None, ())], &subnets, routes, &|| false, |_, number| {
                        ((rounds > 1 && recovers) || Some(number) == first).then_some(number)
                    });
                    Ok(links.into_iter().flat_map(|link| (0..questions.len()).map(move |i| ((link, i), true))).collect())
                },
            );
            if recovers {
                result.unwrap();
                assert_eq!(rounds, 2, "stop when all candidates have been queried");
            } else {
                assert!(result.is_err(), "no socket ever opened");
                assert!(rounds > 1, "setup was never retried");
            }
        }
    }

    #[test]
    fn setup_expiry_retries_uncovered_questions_and_reports_persistent_failure() {
        use crate::discovery::{PTR, SERVICES, browse_with, dns};
        let (_sender, replies) = mpsc::channel();
        for recovers in [true, false] {
            let mut rounds = 0;
            let result = browse_with(
                vec![],
                &|| false,
                |_| {},
                |questions, routes, receive| {
                    rounds += 1;
                    routes(vec![], [1, 2].into());
                    assert!(questions.contains(&dns::question(SERVICES[0], PTR).unwrap()));
                    if recovers && rounds > 1 {
                        return Ok([1, 2].into_iter().flat_map(|link| (0..questions.len()).map(move |i| ((link, i), true))).collect());
                    }
                    // One socket opened, then another bind spent the exchange's remaining time.
                    collect(&replies, || panic!("sent after setup expired"), &[], Instant::now() - EXCHANGE, &|| false, receive)
                },
            );
            assert!(rounds > 1);
            assert_eq!(result.is_ok(), recovers);
        }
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
        collect(
            &replies,
            || Posted::from([((1, 0), Instant::now())]),
            &[home],
            Instant::now(),
            &|| false,
            |_, packet| received.extend(packet.first()),
        )
        .unwrap();
        // The group reply and the on-link unicast reply; not the routed one, one from another link's subnet, one
        // from another port, or a question.
        assert_eq!(received, [1, 2]);
    }

    #[test]
    fn many_unrelated_replies_do_not_end_the_browse_before_a_scanner_answers() {
        let (sender, replies) = mpsc::channel();
        let home = Subnet { link: 1, address: Ipv4Addr::new(192, 168, 1, 20), prefix: 24 };
        for _ in 0..300 {
            sender.send(reply(1, [224, 0, 0, 251], [192, 168, 1, 77], 0)).unwrap();
        }
        sender.send(reply(1, [224, 0, 0, 251], [192, 168, 1, 78], 9)).unwrap();
        drop(sender);
        let mut received = Vec::<u8>::new();
        collect(
            &replies,
            || Posted::from([((1, 0), Instant::now())]),
            &[home],
            Instant::now(),
            &|| false,
            |_, packet| received.extend(packet.first()),
        )
        .unwrap();
        assert_eq!(received.last(), Some(&9), "the scanner's reply after 300 others still reaches discovery");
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
                Posted::from([((1, 0), Instant::now())])
            },
            &[],
            Instant::now(),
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
        collect(&replies, || Posted::from([((1, 0), Instant::now())]), &[], Instant::now(), &cancelled, |_, _| beats.set(beats.get() + 1)).unwrap();
        assert_eq!(asked.get(), 4, "the browse stops on the first time cancel says yes");
        assert!(beats.get() < 15, "cancel ends the browse before its full time");
        assert!(collect(&replies, Posted::new, &[], Instant::now(), &|| false, |_, _| {}).is_err(), "no question left this computer");
    }

    #[test]
    fn a_reply_after_a_failed_repeat_send_is_still_heard() {
        let (sender, replies) = mpsc::channel();
        let home = Subnet { link: 1, address: Ipv4Addr::new(192, 168, 1, 20), prefix: 24 };
        let sends = Cell::new(0);
        let mut sender = Some(sender);
        // The first send goes out; the repeat fails, and only then does the reply to the first arrive.
        let send = || {
            sends.set(sends.get() + 1);
            if sends.get() == 1 {
                return Posted::from([((1, 0), Instant::now())]);
            }
            if let Some(sender) = sender.take() {
                sender.send(reply(1, [224, 0, 0, 251], [192, 168, 1, 77], 7)).unwrap();
            }
            Posted::new()
        };
        let mut heard = Vec::<u8>::new();
        let result = collect(&replies, send, &[home], Instant::now(), &|| false, |_, packet| heard.extend(packet.first()));
        assert_eq!(result.ok(), Some(Sent::from([((1, 0), true)])), "a failed repeat ended the browse or hid the first send");
        assert_eq!(sends.get(), 2, "the questions were not repeated");
        assert_eq!(heard, [7], "the reply that came after the failed repeat was dropped");
    }

    #[test]
    fn each_adapter_and_question_has_its_own_response_window() {
        let start = Instant::now();
        let late = start + Duration::from_millis(1400);
        let sent = Posted::from([((1, 0), start), ((1, 1), late), ((2, 0), late)]);
        let result = response_windows(sent, start + EXCHANGE);
        assert!(result[&(1, 0)] && !result[&(1, 1)] && !result[&(2, 0)]);
    }

    #[test]
    fn late_socket_setup_leaves_too_little_time_for_txt() {
        let (_sender, replies) = mpsc::channel::<Datagram>();
        let sent =
            collect(&replies, || Posted::from([((1, 0), Instant::now())]), &[], Instant::now() - Duration::from_millis(1400), &|| false, |_, _| {})
                .unwrap();
        assert_eq!(sent.get(&(1, 0)), Some(&false));
    }

    #[test]
    fn a_question_first_sent_in_the_repeat_is_not_said_to_have_had_the_whole_window() {
        let (_sender, replies) = mpsc::channel::<Datagram>();
        let sends = Cell::new(0);
        // The first send fails; the repeat, a second in, gets the question out.
        let send = || {
            sends.set(sends.get() + 1);
            if sends.get() == 1 { Posted::new() } else { Posted::from([((1, 0), Instant::now())]) }
        };
        let sent = collect(&replies, send, &[], Instant::now(), &|| false, |_, _| {}).expect("the repeat got the question out");
        assert_eq!(sent, Sent::from([((1, 0), false)]), "a question sent only in the repeat was said to have had the whole window");
    }

    #[test]
    fn a_socket_operation_still_pending_when_the_browse_ends_is_cancelled_and_not_waited_for() {
        // A bind or send that would finish only after 50 more polls.
        let polls = Cell::new(0);
        let status = || {
            polls.set(polls.get() + 1);
            Ok(if polls.get() > 50 { AsyncStatus::Completed } else { AsyncStatus::Started })
        };
        let cancelled = Cell::new(false);
        let result = settle(status, &|| true, || cancelled.set(true), || Ok(()));
        assert!(result.is_err(), "the browse waited for an operation it had outlived");
        assert!(cancelled.get(), "the pending operation was left running");
        assert!(polls.get() < 50, "the wait went on after the browse ended");
        // While the browse runs, the operation is waited for and its result given.
        polls.set(0);
        assert_eq!(settle(status, &|| false, || unreachable!(), || Ok(7)).ok(), Some(7));
    }

    #[test]
    fn an_adapter_whose_group_join_fails_falls_back_to_a_unicast_socket() {
        let fails = || windows::core::Error::from(windows::Win32::Foundation::E_FAIL);
        let closed = std::cell::RefCell::new(Vec::new());
        let close = |socket: &bool| closed.borrow_mut().push(*socket);
        // Binding on 5353 works, joining the group does not: the shared socket is closed and a unicast one is used.
        let (socket, unicast) = shared_or_unicast(Ok, |_| Err(fails()), close).expect("the unicast socket is used");
        assert!(unicast && !socket);
        assert_eq!(*closed.borrow(), [true], "the half-made shared socket was not closed");
        // Both steps work: the shared socket stays.
        let (socket, unicast) = shared_or_unicast(Ok, |_| Ok(()), |_| unreachable!()).unwrap();
        assert!(!unicast && socket);
        // The shared bind fails: the unicast socket is used, nothing to close.
        let listen = |shared: bool| if shared { Err(fails()) } else { Ok(shared) };
        assert!(shared_or_unicast(listen, |_| Ok(()), |_| unreachable!()).unwrap().1);
    }
}
