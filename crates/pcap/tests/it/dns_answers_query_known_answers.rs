use super::support::{eth, ipv4_pkt, pcap, udp};
use craft_pcap::{decode, summarize};

const OWNER: &[u8] = b"\x04_ipp\x04_tcp\x05local\x00";

fn mdns_message(response: bool, answer_count: u16) -> Vec<u8> {
    let mut message = vec![0, 0];
    message.extend((if response { 0x8400u16 } else { 0 }).to_be_bytes());
    message.extend(1u16.to_be_bytes()); // QDCOUNT
    message.extend(answer_count.to_be_bytes());
    message.extend([0; 4]); // NSCOUNT, ARCOUNT
    message.extend(OWNER);
    message.extend([0, 16, 0, 1]); // TXT, IN
    for _ in 0..answer_count {
        message.extend(OWNER);
        message.extend([0, 16, 0x80, 1]); // TXT, cache-flush IN
        message.extend(120u32.to_be_bytes());
        message.extend([0, 6, 5, b't', b'x', b't', b'v', b'e']);
    }
    message
}

fn mdns_frame(message: &[u8]) -> Vec<u8> {
    eth(0x0800, &ipv4_pkt(17, [192, 0, 2, 1], [224, 0, 0, 251], &udp(5353, 5353, message)))
}

#[test]
fn known_answers_in_a_query_are_not_counted_as_dns_answers() {
    let query = mdns_frame(&mdns_message(false, 1));
    let response = mdns_frame(&mdns_message(true, 1));

    // The query's known answer stays available per frame, so the inventory guard is what matters.
    let decoded = decode(1, &query).dns.unwrap();
    assert!(!decoded.response);
    assert_eq!(decoded.answers.len(), 1);

    let response_records = decode(1, &response).dns.unwrap().answers.len();
    let summary = summarize(&pcap(&[query, response]), &|| false).unwrap();
    let counted: u64 = summary.dns_answers.iter().map(|c| c.count).sum();
    assert_eq!(counted, response_records as u64);
}
