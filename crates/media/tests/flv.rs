use craft_media::flv::StreamKind::{Audio, Video};
use craft_media::flv::{self, Error, StreamKind};
use craft_media::{ByteSource, CodecId};

const FIXTURE: &[u8] = include_bytes!("fixtures/flv/avc_aac.flv");
const FIRST_VIDEO_TAG: usize = 382;

// ffprobe -v error -show_packets -show_streams -show_data avc_aac.flv
// Kind, DTS (ms), PTS (ms), payload size, keyframe, FLV tag offset.
const PACKETS: &[(StreamKind, i64, i64, u32, bool, usize)] = &[
    (Video, 0, 100, 50, true, FIRST_VIDEO_TAG),
    (Audio, 57, 57, 238, true, 452),
    (Video, 100, 300, 38, false, 707),
    (Audio, 100, 100, 256, true, 765),
    (Audio, 143, 143, 173, true, 1038),
    (Audio, 185, 185, 153, true, 1228),
    (Video, 200, 200, 13, false, 1398),
    (Audio, 228, 228, 216, true, 1431),
    (Audio, 271, 271, 206, true, 1664),
    (Video, 300, 400, 27, false, 1887),
    (Audio, 313, 313, 118, true, 1934),
    (Audio, 356, 356, 155, true, 2069),
    (Audio, 399, 399, 158, true, 2241),
    (Video, 400, 500, 27, false, 2416),
    (Audio, 441, 441, 228, true, 2463),
    (Audio, 484, 484, 141, true, 2708),
    (Audio, 527, 527, 178, true, 2866),
    (Audio, 569, 569, 198, true, 3061),
];

fn payload_start(kind: StreamKind, tag_at: usize) -> usize {
    // The packet position points to the FLV tag. Skip its header and the codec wrapper.
    tag_at + 11 + if kind == Video { 5 } else { 2 }
}

#[test]
fn reports_codec_configuration_from_the_sequence_headers() {
    let file = flv::open(FIXTURE).unwrap();
    assert_eq!(file.streams().len(), 2);
    let video = file.streams().iter().find(|stream| stream.kind == Video).unwrap().codec_params();
    let audio = file.streams().iter().find(|stream| stream.kind == Audio).unwrap().codec_params();
    assert_eq!(video.codec, CodecId::H264);
    assert_eq!(audio.codec, CodecId::Aac);
    // avcC and AudioSpecificConfig as reported by ffprobe.
    assert_eq!(video.extradata, FIXTURE[312..356]);
    assert_eq!(audio.extradata, [0x13, 0x08, 0x56, 0xe5, 0x00]);
}

#[test]
fn media_packets_keep_file_order_and_can_be_read_independently() {
    let file = flv::open(FIXTURE).unwrap();
    assert_eq!(file.packets().len(), PACKETS.len());
    // Read in reverse to exercise the stored offsets without a sequential cursor.
    for (index, &(kind, dts, pts, size, keyframe, tag_at)) in PACKETS.iter().enumerate().rev() {
        let packet = &file.packets()[index];
        assert_eq!(file.streams()[packet.stream_index].kind, kind, "packet {index}");
        assert_eq!((packet.dts_ms, packet.pts_ms, packet.size(), packet.keyframe), (dts, pts, size, keyframe), "packet {index}");
        let start = payload_start(kind, tag_at);
        assert_eq!(file.read_packet(FIXTURE, index).unwrap(), FIXTURE[start..start + size as usize], "packet {index}");
    }
}

#[test]
fn open_indexes_media_without_reading_packet_payloads() {
    struct MetadataOnly;

    impl ByteSource for MetadataOnly {
        fn len(&self) -> u64 {
            FIXTURE.len() as u64
        }

        fn read_at(&self, offset: u64, buf: &mut [u8]) -> std::io::Result<()> {
            for &(kind, _, _, size, _, tag_at) in PACKETS {
                let first_payload_byte = payload_start(kind, tag_at) as u64;
                let past_payload = first_payload_byte + u64::from(size);
                assert!(offset + buf.len() as u64 <= first_payload_byte || offset >= past_payload, "read packet payload during open");
            }
            FIXTURE.read_at(offset, buf)
        }
    }

    assert_eq!(flv::open(&MetadataOnly).unwrap().packets().len(), PACKETS.len());
}

#[test]
fn signed_decode_and_composition_timestamps_survive_indexing() {
    let mut file = FIXTURE.to_vec();
    file[FIRST_VIDEO_TAG + 4..FIRST_VIDEO_TAG + 8].copy_from_slice(&[0xff, 0xff, 0xe0, 0xff]); // DTS -32 ms
    file[FIRST_VIDEO_TAG + 13..FIRST_VIDEO_TAG + 16].copy_from_slice(&[0xff, 0xff, 0xfb]); // PTS - DTS = -5 ms
    // Include an extended file header. The first PreviousTagSize follows DataOffset.
    file[5..9].copy_from_slice(&12_u32.to_be_bytes());
    file.splice(9..9, [0x12, 0x34, 0x56]);
    let indexed = flv::open(&file).unwrap();
    let packet = &indexed.packets()[0];
    assert_eq!((packet.dts_ms, packet.pts_ms), (-32, -37));
}

fn header(flags: u8) -> Vec<u8> {
    vec![b'F', b'L', b'V', 1, flags, 0, 0, 0, 9, 0, 0, 0, 0]
}

fn push_tag(file: &mut Vec<u8>, kind: u8, body: &[u8]) {
    let size = body.len() as u32;
    file.push(kind);
    file.extend_from_slice(&size.to_be_bytes()[1..]);
    file.extend_from_slice(&[0; 7]); // Timestamp and StreamID.
    file.extend_from_slice(body);
    file.extend_from_slice(&(11 + size).to_be_bytes());
}

#[test]
fn identifies_vp6_when_an_unsupported_audio_tag_precedes_it() {
    let mut file = header(5);
    push_tag(&mut file, 8, &[0x2f, 0]); // MP3 audio.
    push_tag(&mut file, 9, &[0x14, 0, 0]); // VP6 video.
    let error = flv::open(&file).unwrap_err();
    assert!(matches!(error, Error::UnsupportedCodec { kind: Video, id: 4 }));
    assert!(error.to_string().contains("VP6"));
}

#[test]
fn a_late_aac_sequence_header_cannot_configure_earlier_packets() {
    let mut file = header(4);
    push_tag(&mut file, 8, &[0xaf, 1, 0xaa]);
    push_tag(&mut file, 8, &[0xaf, 0, 0x13, 0x08]);
    assert!(matches!(flv::open(&file), Err(Error::Invalid(_))));
}

#[test]
fn repeated_sequence_headers_must_keep_the_same_configuration() {
    let mut file = header(4);
    let config = [0xaf, 0, 0x13, 0x08];
    push_tag(&mut file, 8, &config);
    push_tag(&mut file, 8, &[0xaf, 1, 0xaa]);
    push_tag(&mut file, 8, &config);
    push_tag(&mut file, 8, &[0xaf, 1, 0xbb]);
    let indexed = flv::open(&file).unwrap();
    assert_eq!(indexed.packets().len(), 2);
    push_tag(&mut file, 8, &[0xaf, 0, 0x12, 0x08]); // Switch the declared sample rate.
    assert!(matches!(flv::open(&file), Err(Error::Unsupported(_))));
}

#[test]
fn distinguishes_a_truncated_tag_from_an_invalid_previous_tag_size() {
    assert!(matches!(flv::open(&FIXTURE[..FIXTURE.len() - 1]), Err(Error::Truncated(_))));
    let mut file = FIXTURE.to_vec();
    *file.last_mut().unwrap() ^= 1;
    assert!(matches!(flv::open(&file), Err(Error::Invalid(_))));
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn damaged_flv_never_panics_during_indexing_or_packet_reads() {
    craft_media_testkit::hostile::hammer("AVC/AAC FLV", FIXTURE, 6000, |bytes| {
        if let Ok(file) = flv::open(bytes) {
            for index in [0, file.packets().len().saturating_sub(1), file.packets().len(), usize::MAX] {
                let _ = file.read_packet(bytes, index);
            }
        }
    });
}
