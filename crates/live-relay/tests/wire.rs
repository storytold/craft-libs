use craft_live::{Body, Frame, Scope, Sequence};
use craft_live_relay::{Envelope, MAGIC, VERSION, WireError};

fn round_trip(body: Body, sequence: u64) -> Envelope {
    let envelope = Envelope::new(Sequence(sequence), body);
    let encoded = envelope.encode().expect("encode");
    assert_eq!(Envelope::decode(&encoded).expect("decode"), envelope);
    envelope
}

#[test]
fn every_body_kind_round_trips() {
    round_trip(Body::Command { scope: Scope::new("slide:1"), payload: vec![1, 2, 3] }, 1);
    round_trip(Body::Crdt { kind: "text".to_owned(), payload: vec![4, 5] }, 2);
    round_trip(Body::Frame(Frame::new(vec![0xff, 0x00, 0xfe, 0x80])), 3);
    round_trip(Body::Frame(Frame::new(Vec::new())), u64::MAX);
}

#[test]
fn the_header_carries_the_format_and_the_sequence() {
    let encoded = Envelope::new(Sequence(42), Body::Frame(Frame::new(vec![7]))).encode().expect("encode");
    assert_eq!(&encoded[..4], &MAGIC);
    assert_eq!(u16::from_le_bytes([encoded[4], encoded[5]]), VERSION);
    assert_eq!(Envelope::decode(&encoded).expect("decode").sequence, Sequence(42));
}

#[test]
fn truncation_is_refused_at_every_boundary() {
    let encoded = Envelope::new(Sequence(1), Body::Command { scope: Scope::new("page:1"), payload: vec![9] }).encode().expect("encode");
    for length in 0..encoded.len() {
        assert!(Envelope::decode(&encoded[..length]).is_err(), "length {length} was accepted");
    }
}

#[test]
fn trailing_bytes_are_refused() {
    let mut encoded = Envelope::new(Sequence(1), Body::Frame(Frame::new(vec![1]))).encode().expect("encode");
    encoded.push(0);
    assert_eq!(Envelope::decode(&encoded), Err(WireError::Trailing));
}

#[test]
fn a_foreign_magic_version_or_tag_is_refused() {
    let encoded = Envelope::new(Sequence(1), Body::Frame(Frame::new(vec![1]))).encode().expect("encode");

    let mut magic = encoded.clone();
    magic[0] = b'X';
    assert_eq!(Envelope::decode(&magic), Err(WireError::Magic));

    let mut version = encoded.clone();
    version[4] = 2;
    assert_eq!(Envelope::decode(&version), Err(WireError::Version(2)));

    let mut tag = encoded;
    tag[14] = 9;
    assert_eq!(Envelope::decode(&tag), Err(WireError::Kind(9)));
}

#[test]
fn a_non_utf8_scope_is_refused() {
    let mut encoded = Envelope::new(Sequence(1), Body::Command { scope: Scope::new("page:1"), payload: vec![] }).encode().expect("encode");
    // Header (15) + tag (1) + scope length (4); the first scope byte.
    encoded[20] = 0xff;
    assert_eq!(Envelope::decode(&encoded), Err(WireError::Utf8));
}

#[test]
fn a_field_above_the_limit_is_refused_before_allocating() {
    let mut encoded = Vec::new();
    encoded.extend_from_slice(&MAGIC);
    encoded.extend_from_slice(&VERSION.to_le_bytes());
    encoded.extend_from_slice(&0u64.to_le_bytes());
    encoded.push(2);
    encoded.extend_from_slice(&(64u32 * 1024 * 1024 + 1).to_le_bytes());
    assert_eq!(Envelope::decode(&encoded), Err(WireError::TooLarge));
}
