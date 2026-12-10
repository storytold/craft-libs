//! The endpoint inventory counts both ends of every frame, including a frame
//! whose source and destination address are the same (loopback).

use super::support::{eth, ipv4_pkt, pcap, udp};
use craft_pcap::{Summary, summarize};

fn frame(src: [u8; 4], dst: [u8; 4]) -> Vec<u8> {
    eth(0x0800, &ipv4_pkt(17, src, dst, &udp(1000, 2000, b"body")))
}

fn endpoint_frames(summary: &Summary) -> u64 {
    summary.endpoints.iter().map(|count| count.count).sum()
}

#[test]
fn a_frame_addressed_to_itself_counts_both_ends() {
    // Three frames from one host's port to another port on the same host.
    let alone = vec![frame([127, 0, 0, 1], [127, 0, 0, 1]); 3];
    // The same three frames between two hosts: two endpoints, one per host.
    let apart = vec![frame([10, 0, 0, 1], [10, 0, 0, 2]); 3];

    let alone = summarize(&pcap(&alone), &|| false).unwrap();
    let apart = summarize(&pcap(&apart), &|| false).unwrap();

    assert_eq!(alone.endpoints.len(), 1);
    assert_eq!(apart.endpoints.len(), 2);
    // Both captures carry the same frames, so they record the same number of
    // frame ends; one address holds both of them in the first.
    assert_eq!(endpoint_frames(&alone), endpoint_frames(&apart));
    assert_eq!(endpoint_frames(&alone), 2 * alone.flows[0].packets);
}
