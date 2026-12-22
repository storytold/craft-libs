use super::support::{ipv4_pkt, udp};
use craft_pcap::{Dns, decode};

/// A response whose answer count exceeds the retained 64-record cap is recorded as
/// incomplete rather than silently dropping the excess answers.
#[test]
fn dns_answer_count_above_cap_marks_incomplete() {
    for count in [64usize, 65] {
        let mut msg = vec![0, 1, 0x81, 0x80, 0, 1, (count >> 8) as u8, count as u8, 0, 0, 0, 0];
        msg.extend(b"\x07example\x03com\x00\x00\x01\x00\x01");
        for i in 0..count {
            msg.extend([0xc0, 0x0c]);
            msg.extend([0, 1, 0, 1]);
            msg.extend([0, 0, 0, 60]);
            msg.extend([0, 4, 10, 0, (i >> 8) as u8, i as u8]);
        }
        let dns: Dns = decode(101, &ipv4_pkt(17, [1, 1, 1, 1], [2, 2, 2, 2], &udp(53, 40000, &msg))).dns.unwrap();
        assert_eq!(dns.answers.len(), count.min(64));
        assert_eq!(dns.incomplete, count > 64);
    }
}
