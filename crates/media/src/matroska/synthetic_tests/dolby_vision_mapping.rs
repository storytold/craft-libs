//! The Dolby Vision configuration of a video track, from its block addition mappings (RFC 9559
//! `BlockAdditionMapping`; the `dvcC`, `dvvC` and `dvwC` mappings of the Matroska codec
//! specifications).

use super::*;
use crate::dolby_vision::{BaseLayer, DolbyVisionSummary};

/// The record of an original iPhone recording: profile 8, level 4, RPU and base layer present,
/// compatibility ID 4 (an HLG base layer).
const DVVC_8_4: [u8; 24] = [1, 0, 0x10, 0x25, 0x40, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
/// Profile 5, level 4, RPU and base layer present, compatibility ID 0: a base layer that shows only
/// with the Dolby Vision metadata.
const DVCC_5_4: [u8; 24] = [1, 0, 0x0A, 0x25, 0x00, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
/// Nine bytes, one more than an unsigned integer holds. Its first 8 are `dvvC` with leading zeros,
/// so a reader that took only those would read `dvvC`, which the element doesn't state.
const OVERLONG_TYPE: &[u8] = &[0, 0, 0, 0, b'd', b'v', b'v', b'C', 0xFF];

/// `children` as consecutive elements.
fn fields(children: &[(u32, &[u8])]) -> Vec<u8> {
    let mut out = Vec::new();
    for &(id, data) in children {
        el(&mut out, id, data);
    }
    out
}

/// Element `id` holding `data` but declaring `declared` bytes, more than it holds, so it runs past
/// the end of the element around it.
fn overrunning(id: u32, declared: usize, data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    write_id(&mut out, id);
    ebml::write_size(&mut out, declared as u64, 1);
    out.extend_from_slice(data);
    out
}

/// The ID of element `id` with no size after it: a header cut off by the end of the element around
/// it.
fn cut_header(id: u32) -> Vec<u8> {
    let mut out = Vec::new();
    write_id(&mut out, id);
    out
}

/// A `BlockAdditionMapping` whose body is `body`.
fn mapping_of(body: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    el(&mut out, BLOCK_ADDITION_MAPPING, body);
    out
}

/// A `BlockAdditionMapping` holding `children`, in order.
fn mapping(children: &[(u32, &[u8])]) -> Vec<u8> {
    mapping_of(&fields(children))
}

/// A Dolby Vision mapping as a muxer writes one: a name, the type `kind` (a FourCC, which as a
/// big-endian unsigned integer is its own bytes) and the record.
fn dolby_vision(kind: &[u8; 4], record: &[u8]) -> Vec<u8> {
    mapping(&[(BLOCK_ADD_ID_NAME, b"Dolby Vision configuration"), (BLOCK_ADD_ID_TYPE, kind), (BLOCK_ADD_ID_EXTRA_DATA, record)])
}

/// The body of `TrackEntry` `number` of `TrackType` `track_type`, starting with `mappings`: the
/// order of a track entry's children is free, so a mapping can come before `TrackType`.
fn entry(number: u64, track_type: u64, mappings: &[u8]) -> Vec<u8> {
    let mut e = mappings.to_vec();
    el_uint(&mut e, TRACK_NUMBER, number);
    el_uint(&mut e, TRACK_TYPE, track_type);
    el_str(&mut e, CODEC_ID, if track_type == 1 { "V_MPEGH/ISO/HEVC" } else { "A_OPUS" });
    e
}

/// The Dolby Vision configuration read from a file whose one video track has `mappings`.
fn configuration(mappings: &[u8]) -> Option<DolbyVisionSummary> {
    let bytes = with_tracks(&[entry(1, 1, mappings)], 0, &[]);
    open_with(&bytes[..], &OpenOptions::default()).unwrap().tracks[0].dolby_vision
}

/// Video track entries whose Dolby Vision mapping is malformed, repeated or out of place, each with
/// what is wrong with it, and an audio track entry with a good mapping.
fn hostile_entries() -> Vec<(&'static str, Vec<u8>)> {
    let good = dolby_vision(b"dvvC", &DVVC_8_4);
    // A record that declares 24 bytes, in a mapping that ends after 10 of them.
    let cut_record = [fields(&[(BLOCK_ADD_ID_TYPE, b"dvvC")]), overrunning(BLOCK_ADD_ID_EXTRA_DATA, DVVC_8_4.len(), &DVVC_8_4[..10])].concat();
    // A type that declares 5 bytes, in a mapping that ends after its first 4: what it states is not
    // `dvvC`, though those 4 bytes are.
    let cut_type = [fields(&[(BLOCK_ADD_ID_EXTRA_DATA, &DVVC_8_4)]), overrunning(BLOCK_ADD_ID_TYPE, 5, b"dvvC")].concat();
    // A whole record, in a mapping that declares one byte more than its track entry holds.
    let body = fields(&[(BLOCK_ADD_ID_TYPE, b"dvvC"), (BLOCK_ADD_ID_EXTRA_DATA, &DVVC_8_4)]);
    let cut_mapping = overrunning(BLOCK_ADDITION_MAPPING, body.len() + 1, &body);
    vec![
        ("a record shorter than 5 bytes", entry(2, 1, &dolby_vision(b"dvvC", &DVVC_8_4[..4]))),
        ("a record longer than 24 bytes", entry(3, 1, &dolby_vision(b"dvvC", &[&DVVC_8_4[..], &[0]].concat()))),
        ("a record cut short by the end of its mapping", entry(4, 1, &mapping_of(&cut_record))),
        ("a type cut short by the end of its mapping", entry(5, 1, &mapping_of(&cut_type))),
        ("a mapping cut short by the end of its track entry", [entry(6, 1, &[]), cut_mapping].concat()),
        ("a second Dolby Vision mapping", entry(7, 1, &[dolby_vision(b"dvcC", &DVCC_5_4), good.clone()].concat())),
        ("an unreadable Dolby Vision mapping before a good one", entry(8, 1, &[dolby_vision(b"dvvC", &DVVC_8_4[..4]), good.clone()].concat())),
        (
            "a mapping that states its type twice",
            entry(9, 1, &mapping(&[(BLOCK_ADD_ID_TYPE, b"dvvC"), (BLOCK_ADD_ID_TYPE, b"dvvC"), (BLOCK_ADD_ID_EXTRA_DATA, &DVVC_8_4)])),
        ),
        (
            "a mapping that states its record twice",
            entry(10, 1, &mapping(&[(BLOCK_ADD_ID_TYPE, b"dvvC"), (BLOCK_ADD_ID_EXTRA_DATA, &DVVC_8_4), (BLOCK_ADD_ID_EXTRA_DATA, &DVVC_8_4)])),
        ),
        ("a record in a mapping of another type", entry(11, 1, &mapping(&[(BLOCK_ADD_ID_TYPE, &[4]), (BLOCK_ADD_ID_EXTRA_DATA, &DVVC_8_4)]))),
        ("a Dolby Vision mapping on an audio track", entry(12, 2, &good)),
        (
            "a type longer than an unsigned integer",
            entry(13, 1, &mapping(&[(BLOCK_ADD_ID_TYPE, OVERLONG_TYPE), (BLOCK_ADD_ID_EXTRA_DATA, &DVVC_8_4)])),
        ),
        // A second record could follow the header that doesn't decode.
        ("a record header cut off by the end of its mapping", entry(14, 1, &mapping_of(&[body, cut_header(BLOCK_ADD_ID_EXTRA_DATA)].concat()))),
        // A second mapping could follow the header that doesn't decode.
        ("a mapping header cut off by the end of its track entry", [entry(15, 1, &good), cut_header(BLOCK_ADDITION_MAPPING)].concat()),
        // The first mapping's type could be `dvvC`.
        ("a type header cut off before a good mapping", entry(16, 1, &[mapping_of(&cut_header(BLOCK_ADD_ID_TYPE)), good.clone()].concat())),
    ]
}

/// A file whose first track has a good Dolby Vision mapping and whose other tracks are
/// [`hostile_entries`]; a seed of the hostile-input sweep.
pub(super) fn hostile_mappings_file() -> Vec<u8> {
    let entries: Vec<Vec<u8>> =
        std::iter::once(entry(1, 1, &dolby_vision(b"dvvC", &DVVC_8_4))).chain(hostile_entries().into_iter().map(|(_, e)| e)).collect();
    with_tracks(&entries, 0, &[])
}

/// A video track's Dolby Vision mapping is its configuration, also before `TrackType` and beside a
/// mapping of another type; the same track without it has none.
#[test]
fn a_video_tracks_dolby_vision_mapping_is_its_configuration() {
    let camera = configuration(&dolby_vision(b"dvvC", &DVVC_8_4)).unwrap();
    assert_eq!((camera.profile, camera.level, camera.base_layer()), (8, 4, BaseLayer::Hlg));
    assert!(camera.base_layer_compatible());
    assert_eq!(configuration(&[]), None);

    let profile_5 = configuration(&dolby_vision(b"dvcC", &DVCC_5_4)).unwrap();
    assert_eq!((profile_5.profile, profile_5.base_layer()), (5, BaseLayer::None));
    assert!(!profile_5.base_layer_compatible());

    // ITU-T T.35 metadata (type 4) in the block additions with ID 2 is not a second configuration.
    let t35 = mapping(&[(BLOCK_ADD_ID_VALUE, &[2]), (BLOCK_ADD_ID_TYPE, &[4])]);
    assert_eq!(configuration(&[t35, dolby_vision(b"dvvC", &DVVC_8_4)].concat()), Some(camera));

    // An unsigned integer may have leading zeros, up to 8 bytes in all.
    let padded: &[u8] = &[0, 0, 0, 0, b'd', b'v', b'v', b'C'];
    assert_eq!(configuration(&mapping(&[(BLOCK_ADD_ID_TYPE, padded), (BLOCK_ADD_ID_EXTRA_DATA, &DVVC_8_4)])), Some(camera));

    // An over-long type decodes, and it isn't a Dolby Vision type. Unlike a header that doesn't
    // decode, it hides nothing, so its mapping isn't a Dolby Vision mapping and a good one beside
    // it still reads.
    let long_map = mapping(&[(BLOCK_ADD_ID_TYPE, OVERLONG_TYPE), (BLOCK_ADD_ID_EXTRA_DATA, &DVVC_8_4)]);
    assert_eq!(configuration(&[long_map, dolby_vision(b"dvvC", &DVVC_8_4)].concat()), Some(camera));
}

/// A malformed, repeated or misplaced Dolby Vision mapping reads as no configuration, and the
/// track and the file are read as they would be without it.
#[test]
fn malformed_repeated_or_misplaced_dolby_vision_mappings_read_as_none() {
    let cases = hostile_entries();
    let bytes = hostile_mappings_file();
    let file = open_with(&bytes[..], &OpenOptions::default()).unwrap();
    assert_eq!(file.tracks.len(), cases.len() + 1, "every track is read");
    assert_eq!(file.tracks[0].dolby_vision.map(|d| d.profile), Some(8), "the good mapping beside them");
    for ((what, _), track) in cases.iter().zip(&file.tracks[1..]) {
        assert_eq!(track.dolby_vision, None, "{what}");
    }
}
