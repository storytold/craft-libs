use super::support::{dns_query, eth, ipv4_pkt, pcap, tcp, udp};
use craft_pcap::{Count, decode, summarize};

fn many_questions(count: u16) -> Vec<u8> {
    let mut msg = vec![0, 1, 0, 0];
    msg.extend(count.to_be_bytes());
    msg.extend([0, 0, 0, 0, 0, 0]);
    for i in 0..count {
        let name = format!("h{i}.example.com");
        for part in name.split('.') {
            msg.push(part.len() as u8);
            msg.extend(part.as_bytes());
        }
        msg.push(0);
        msg.extend([0, 1, 0, 1]);
    }
    msg
}

#[test]
fn a_large_question_count_is_reported_instead_of_dropped_silently() {
    let msg = many_questions(65);
    let decoded = decode(101, &ipv4_pkt(17, [1, 1, 1, 1], [2, 2, 2, 2], &udp(100, 53, &msg)));
    assert!(decoded.note.is_some(), "large counts must leave a note");
    assert!(decoded.protocols.contains(&"dns?"), "large counts must still be reported, as undecoded DNS");
    assert!(!decoded.protocols.contains(&"dns"), "an undecoded message is not counted as DNS");
    assert!(decoded.dns.is_none(), "the 64-question limit is retained");
}

#[test]
fn an_opcode_above_six_is_reported_instead_of_dropped_silently() {
    let mut msg = vec![0, 1, 0b0111_0000u8, 0x00]; // opcode 7
    msg.extend([0, 1, 0, 0, 0, 0, 0, 0]);
    msg.extend(b"\x07example\x03com\x00\x00\x01\x00\x01");
    let decoded = decode(101, &ipv4_pkt(17, [1, 1, 1, 1], [2, 2, 2, 2], &udp(100, 53, &msg)));
    assert!(decoded.note.is_some(), "unsupported opcodes must leave a note");
    assert!(decoded.protocols.contains(&"dns?"), "unsupported opcodes must still be reported, as undecoded DNS");
    assert!(!decoded.protocols.contains(&"dns"));
}

#[test]
fn a_questionless_answerless_message_is_reported_instead_of_dropped_silently() {
    // qd=0, an=0 but a (bogus) authority section count of 0 too: report rather than vanish.
    let msg = vec![0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    let decoded = decode(101, &ipv4_pkt(17, [1, 1, 1, 1], [2, 2, 2, 2], &udp(100, 53, &msg)));
    assert!(decoded.note.is_some(), "questionless/answerless messages must leave a note");
    assert!(decoded.protocols.contains(&"dns?"), "questionless/answerless messages must still be reported, as undecoded DNS");
    assert!(!decoded.protocols.contains(&"dns"));
}

#[test]
fn a_port_53_or_5353_payload_that_is_not_dns_is_not_counted_as_dns() {
    let (client, server) = ([10, 0, 0, 1], [10, 0, 0, 2]);
    // A header that no DNS message carries: opcode 7 is unassigned.
    let tunnel = [0x00, 0x01, 0x38, 0x00, 0, 0, 0, 0, 0, 0, 0, 0];
    let mut framed_tunnel = (tunnel.len() as u16).to_be_bytes().to_vec();
    framed_tunnel.extend(tunnel);
    // The same bytes on UDP and TCP port 53 and on UDP port 5353, each on a flow of its own.
    let not_dns = [
        eth(0x0800, &ipv4_pkt(17, client, server, &udp(40001, 53, &tunnel))),
        eth(0x0800, &ipv4_pkt(6, client, server, &tcp(40002, 53, 0x18, &framed_tunnel))),
        eth(0x0800, &ipv4_pkt(17, client, server, &udp(40003, 5353, &tunnel))),
    ];
    // A query that decodes, over UDP and over TCP.
    let query = dns_query();
    let mut framed_query = (query.len() as u16).to_be_bytes().to_vec();
    framed_query.extend(&query);
    let queries = [
        eth(0x0800, &ipv4_pkt(17, client, server, &udp(40004, 53, &query))),
        eth(0x0800, &ipv4_pkt(6, client, server, &tcp(40005, 53, 0x18, &framed_query))),
    ];

    let mut frames = not_dns.to_vec();
    frames.extend(queries.iter().cloned());
    let s = summarize(&pcap(&frames), &|| false).unwrap();
    let count = |tally: &[Count], value: &str| tally.iter().find(|c| c.value == value).map_or(0, |c| c.count);
    let frames_ending = |suffix: &str| s.stacks.iter().filter(|c| c.value.ends_with(suffix)).map(|c| c.count).sum::<u64>();
    let flows_listing = |app: &str| s.flows.iter().filter(|f| f.applications.contains(app)).count();

    assert_eq!(count(&s.protocols, "dns"), queries.len() as u64, "only the decoded queries count as DNS");
    assert_eq!(count(&s.protocols, "mdns"), 0, "nothing decoded as mDNS");
    assert_eq!(frames_ending(":dns"), queries.len() as u64, "only the decoded queries leave a dns stack");
    assert_eq!(frames_ending(":mdns"), 0, "no frame leaves an mdns stack");
    assert_eq!(flows_listing("dns"), queries.len(), "only the flows carrying a decoded query list dns");
    assert_eq!(flows_listing("mdns"), 0, "no flow lists mdns");
}
