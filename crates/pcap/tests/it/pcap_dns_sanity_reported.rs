use super::support::{ipv4_pkt, udp};
use craft_pcap::decode;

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
    assert!(decoded.protocols.contains(&"dns"), "large counts must still be labelled as DNS");
    assert!(decoded.dns.is_none(), "the 64-question limit is retained");
}

#[test]
fn an_opcode_above_six_is_reported_instead_of_dropped_silently() {
    let mut msg = vec![0, 1, 0b0111_0000u8, 0x00]; // opcode 7
    msg.extend([0, 1, 0, 0, 0, 0, 0, 0]);
    msg.extend(b"\x07example\x03com\x00\x00\x01\x00\x01");
    let decoded = decode(101, &ipv4_pkt(17, [1, 1, 1, 1], [2, 2, 2, 2], &udp(100, 53, &msg)));
    assert!(decoded.note.is_some(), "unsupported opcodes must leave a note");
    assert!(decoded.protocols.contains(&"dns"));
}

#[test]
fn a_questionless_answerless_message_is_reported_instead_of_dropped_silently() {
    // qd=0, an=0 but a (bogus) authority section count of 0 too: report rather than vanish.
    let msg = vec![0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    let decoded = decode(101, &ipv4_pkt(17, [1, 1, 1, 1], [2, 2, 2, 2], &udp(100, 53, &msg)));
    assert!(decoded.note.is_some(), "questionless/answerless messages must leave a note");
    assert!(decoded.protocols.contains(&"dns"));
}
