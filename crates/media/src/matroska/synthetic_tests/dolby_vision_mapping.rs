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

/// Element `id` whose size is the "unknown size" marker: it states no size, so the element around it
/// holds everything after it as its own.
fn no_size(id: u32, data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    write_id(&mut out, id);
    write_unknown_size(&mut out, 1);
    out.extend_from_slice(data);
    out
}

/// A `BlockAdditionMapping` whose body is `body`.
fn mapping_of(body: &[u8]) -> Vec<u8> {
    el_to(BLOCK_ADDITION_MAPPING, body)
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
fn track_body(number: u64, track_type: u64, mappings: &[u8]) -> Vec<u8> {
    let mut e = mappings.to_vec();
    el_uint(&mut e, TRACK_NUMBER, number);
    el_uint(&mut e, TRACK_TYPE, track_type);
    el_str(&mut e, CODEC_ID, if track_type == 1 { "V_MPEGH/ISO/HEVC" } else { "A_OPUS" });
    e
}

/// A whole `TrackEntry` element whose body is `body`.
fn track_entry(body: &[u8]) -> Vec<u8> {
    el_to(TRACK_ENTRY, body)
}

/// A whole `TrackEntry` element whose body is [`track_body`]`(number, track_type, mappings)`.
fn entry(number: u64, track_type: u64, mappings: &[u8]) -> Vec<u8> {
    track_entry(&track_body(number, track_type, mappings))
}

/// The Dolby Vision configuration read from a file whose one video track has `mappings`.
fn configuration(mappings: &[u8]) -> Option<DolbyVisionSummary> {
    let bytes = with_tracks(&[track_body(1, 1, mappings)], 0, &[]);
    open_with(&bytes[..], &OpenOptions::default()).unwrap().tracks[0].dolby_vision
}

/// `TrackEntry` elements for video tracks whose Dolby Vision mapping is malformed, repeated or
/// out of place, each with what is wrong with it; the last one's entry itself is cut short.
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
    let doubled_type = mapping(&[(BLOCK_ADD_ID_TYPE, b"dvvC"), (BLOCK_ADD_ID_TYPE, b"dvvC"), (BLOCK_ADD_ID_EXTRA_DATA, &DVVC_8_4)]);
    let doubled_record = mapping(&[(BLOCK_ADD_ID_TYPE, b"dvvC"), (BLOCK_ADD_ID_EXTRA_DATA, &DVVC_8_4), (BLOCK_ADD_ID_EXTRA_DATA, &DVVC_8_4)]);
    let other_type = mapping(&[(BLOCK_ADD_ID_TYPE, &[4]), (BLOCK_ADD_ID_EXTRA_DATA, &DVVC_8_4)]);
    let overlong_type = mapping(&[(BLOCK_ADD_ID_TYPE, OVERLONG_TYPE), (BLOCK_ADD_ID_EXTRA_DATA, &DVVC_8_4)]);
    let cut_type_map = mapping_of(&overrunning(BLOCK_ADD_ID_TYPE, 4, b"dvv"));
    let cut_record_header = mapping_of(&[body.clone(), cut_header(BLOCK_ADD_ID_EXTRA_DATA)].concat());
    let cut_mapping_header = [track_body(15, 1, &good), cut_header(BLOCK_ADDITION_MAPPING)].concat();
    let cut_type_header = [mapping_of(&cut_header(BLOCK_ADD_ID_TYPE)), good.clone()].concat();
    let cut_short_type = [cut_type_map, good.clone()].concat();
    let typeless_cut = [track_body(18, 1, &good), overrunning(BLOCK_ADDITION_MAPPING, 1, &[])].concat();
    // A mapping that states no size takes the rest of its track entry as its own, so the second
    // Dolby Vision mapping written after it is inside it, or not, unknown.
    let sizeless_mapping = [track_body(19, 1, &[]), no_size(BLOCK_ADDITION_MAPPING, &body), good.clone()].concat();
    // A record that states no size states no record: what it holds is whatever follows it.
    let sizeless_record = [fields(&[(BLOCK_ADD_ID_TYPE, b"dvvC")]), no_size(BLOCK_ADD_ID_EXTRA_DATA, &DVVC_8_4)].concat();
    // A type that states no size states no type, and a second type could be inside what it takes in.
    let sizeless_type = [el_to(BLOCK_ADD_ID_EXTRA_DATA, &DVVC_8_4), no_size(BLOCK_ADD_ID_TYPE, b"dvvC")].concat();
    // A type that states no size and holds 8 zero bytes: the bytes it takes in after those could
    // still make a Dolby Vision type, so this mapping could be one.
    let sizeless_type_map = mapping_of(&no_size(BLOCK_ADD_ID_TYPE, &[0; 8]));
    // A mapping that states no size on its own: its record is whatever follows it, which the
    // muxer didn't write as its record.
    let sizeless_alone = [track_body(23, 1, &[]), no_size(BLOCK_ADDITION_MAPPING, &body)].concat();
    // A mapping of another type that states no size, between two good mappings: it takes in the
    // second, which is inside it or a second Dolby Vision mapping, unknown.
    let sizeless_other = [track_body(24, 1, &good), no_size(BLOCK_ADDITION_MAPPING, &fields(&[(BLOCK_ADD_ID_TYPE, &[4])])), good.clone()].concat();
    // An element of the track entry that states no size takes in the second Dolby Vision mapping
    // written after it, which is inside it or the entry's own, unknown.
    let sizeless_child = [track_body(25, 1, &good), no_size(VIDEO, &good)].concat();
    // A mapping whose name states no size takes in the `dvvC` type and record after it, which are
    // inside the name or the mapping's own, unknown: it could be a second Dolby Vision mapping.
    let hidden_type = mapping_of(&no_size(BLOCK_ADD_ID_NAME, &body));
    let cut_entry = track_body(28, 1, &good);
    // The name declares 10 bytes and holds 2, beside a whole type and record. What the name lacks
    // could be a second type or record, so the mapping reads no configuration even though it, its
    // type and its record are each whole.
    let cut_name = mapping_of(&[body.clone(), overrunning(BLOCK_ADD_ID_NAME, 10, b"Hi")].concat());
    vec![
        ("a record shorter than 5 bytes", entry(2, 1, &dolby_vision(b"dvvC", &DVVC_8_4[..4]))),
        ("a record longer than 24 bytes", entry(3, 1, &dolby_vision(b"dvvC", &[&DVVC_8_4[..], &[0]].concat()))),
        ("a record cut short by the end of its mapping", entry(4, 1, &mapping_of(&cut_record))),
        ("a type cut short by the end of its mapping", entry(5, 1, &mapping_of(&cut_type))),
        ("a mapping cut short by the end of its track entry", track_entry(&[track_body(6, 1, &[]), cut_mapping].concat())),
        ("a second Dolby Vision mapping", entry(7, 1, &[dolby_vision(b"dvcC", &DVCC_5_4), good.clone()].concat())),
        ("an unreadable Dolby Vision mapping before a good one", entry(8, 1, &[dolby_vision(b"dvvC", &DVVC_8_4[..4]), good.clone()].concat())),
        ("a mapping that states its type twice", entry(9, 1, &doubled_type)),
        ("a mapping that states its record twice", entry(10, 1, &doubled_record)),
        ("a record in a mapping of another type", entry(11, 1, &other_type)),
        ("a Dolby Vision mapping on an audio track", entry(12, 2, &good)),
        ("a type longer than an unsigned integer", entry(13, 1, &overlong_type)),
        // A second record could follow the header that doesn't decode.
        ("a record header cut off by the end of its mapping", entry(14, 1, &cut_record_header)),
        // A second mapping could follow the header that doesn't decode.
        ("a mapping header cut off by the end of its track entry", track_entry(&cut_mapping_header)),
        // The first mapping's type could be `dvvC`.
        ("a type header cut off before a good mapping", entry(16, 1, &cut_type_header)),
        // The first mapping's type declares 4 bytes and holds `dvv`: its last byte could make it `dvvC`.
        ("a type cut short before a good mapping", entry(17, 1, &cut_short_type)),
        // A mapping that states no type and declares one byte more than its track entry holds: the
        // missing byte could start a `dvvC` type.
        ("a typeless mapping cut short after a good mapping", track_entry(&typeless_cut)),
        // The mapping that states no size takes in the good mapping written after it.
        ("a mapping that states no size before a good mapping", track_entry(&sizeless_mapping)),
        ("a record that states no size", entry(20, 1, &mapping_of(&sizeless_record))),
        ("a type that states no size", entry(21, 1, &mapping_of(&sizeless_type))),
        // The type states no size and holds 8 zero bytes: what it takes in after them could make it
        // a Dolby Vision type, so this mapping could be a second one.
        ("a mapping whose type states no size before a good mapping", entry(22, 1, &[sizeless_type_map, good.clone()].concat())),
        ("a mapping that states no size on its own", track_entry(&sizeless_alone)),
        ("a mapping of another type that states no size between two good mappings", track_entry(&sizeless_other)),
        ("a good mapping before a track entry element that states no size", track_entry(&sizeless_child)),
        ("a mapping whose name states no size before a good mapping", entry(26, 1, &[hidden_type, good.clone()].concat())),
        ("a name cut short by the end of its mapping", entry(27, 1, &cut_name)),
        // The entry declares 100 bytes more than its `Tracks` element holds: a second mapping could
        // be written in them.
        ("a track entry cut short by the end of `Tracks`", overrunning(TRACK_ENTRY, cut_entry.len() + 100, &cut_entry)),
    ]
}

/// A file whose first track has a good Dolby Vision mapping and whose other tracks are
/// [`hostile_entries`]; a seed of the hostile-input sweep.
pub(super) fn hostile_mappings_file() -> Vec<u8> {
    let entries: Vec<Vec<u8>> =
        std::iter::once(entry(1, 1, &dolby_vision(b"dvvC", &DVVC_8_4))).chain(hostile_entries().into_iter().map(|(_, e)| e)).collect();
    with_track_entries(&entries, 0, &[])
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

    // A mapping of another type (T.35's type 4) whose record is cut short: its type is whole and
    // not a Dolby Vision one, and the bytes missing from the record are inside the record, so its
    // mapping cannot be a Dolby Vision one and a good mapping beside it still reads.
    let t35_short =
        mapping_of(&[fields(&[(BLOCK_ADD_ID_TYPE, &[4])]), overrunning(BLOCK_ADD_ID_EXTRA_DATA, DVVC_8_4.len(), &DVVC_8_4[..10])].concat());
    assert_eq!(configuration(&[t35_short, dolby_vision(b"dvvC", &DVVC_8_4)].concat()), Some(camera));

    // A whole mapping that states no type has the default type 0 (RFC 9559 §5.1.4.1.17.3), which is
    // not a Dolby Vision one: a good mapping beside it still reads.
    assert_eq!(configuration(&[mapping_of(&[]), dolby_vision(b"dvvC", &DVVC_8_4)].concat()), Some(camera));

    // A type cut short by the end of its mapping after holding 8 bytes declares more than an
    // unsigned integer holds, so its whole can't state a Dolby Vision type: a good mapping beside
    // it still reads.
    let cut_eight = mapping_of(&[fields(&[(BLOCK_ADD_ID_EXTRA_DATA, &DVVC_8_4)]), overrunning(BLOCK_ADD_ID_TYPE, 9, padded)].concat());
    assert_eq!(configuration(&[cut_eight, dolby_vision(b"dvvC", &DVVC_8_4)].concat()), Some(camera));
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

/// A track entry that states no size takes the rest of `Tracks` as its own, so a mapping written
/// after it is inside that entry or not, unknown: the track reads no configuration.
#[test]
fn a_track_entry_that_states_no_size_reads_no_configuration() {
    let bytes = with_track_entries(&[no_size(TRACK_ENTRY, &track_body(1, 1, &[])), dolby_vision(b"dvvC", &DVVC_8_4)], 0, &[]);
    let file = open_with(&bytes[..], &OpenOptions::default()).unwrap();
    assert_eq!(file.tracks.len(), 1, "the entry takes in what comes after it in `Tracks`");
    assert_eq!(file.tracks[0].dolby_vision, None, "the mapping written after the track entry is not this track's");
}
