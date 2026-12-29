use super::{Cursor, MAX_HEADER, Member, SIGNATURE, read};
use crate::sbsar::{Error, Limits};

const SOLID: &[u8] = include_bytes!("../../tests/data/solid.sbsar");
const SEPARATE: &[u8] = include_bytes!("../../tests/data/separate.sbsar");
const DESCRIPTION: &[u8] = include_bytes!("../../tests/data/package/assemblies/content/0000/bricks.xml");
const COMPILED: &[u8] = include_bytes!("../../tests/data/package/assemblies/content/0000/bricks.sbsasm");
const ICON: &[u8] = include_bytes!("../../tests/data/package/assemblies/content/0000/icon.png");

const STORED: &[u8] = &[1, 0x01, 0x00];
const LZMA2: &[u8] = &[1, 0x21, 0x21, 1, 0];

/// One packed block of a test archive that holds one file.
pub(crate) struct Block<'a> {
    path: &'a str,
    /// The coder count, then the coder, as the header stores them.
    coder: &'a [u8],
    packed: &'a [u8],
    unpacked: u64,
}

pub(crate) fn stored<'a>(path: &'a str, data: &'a [u8]) -> Block<'a> {
    Block { path, coder: STORED, packed: data, unpacked: data.len() as u64 }
}

fn crc(data: &[u8]) -> [u8; 4] {
    let mut crc = flate2::Crc::new();
    crc.update(data);
    crc.sum().to_le_bytes()
}

fn number(value: usize) -> Vec<u8> {
    let mut bytes = vec![0xff];
    bytes.extend((value as u64).to_le_bytes());
    bytes
}

/// An archive with `header` after `packed`, and checksums that match.
fn archive(packed: &[u8], header: &[u8]) -> Vec<u8> {
    let mut start = Vec::new();
    start.extend((packed.len() as u64).to_le_bytes());
    start.extend((header.len() as u64).to_le_bytes());
    start.extend(crc(header));
    [&SIGNATURE[..], &[0, 4], &crc(&start), &start, packed, header].concat()
}

/// A plain header for `blocks`, without checksums of the files.
fn header(blocks: &[Block<'_>]) -> Vec<u8> {
    let count = number(blocks.len());
    let mut header = vec![0x01, 0x04, 0x06, 0];
    header.extend(&count);
    header.push(0x09);
    header.extend(blocks.iter().flat_map(|block| number(block.packed.len())));
    header.extend([0, 0x07, 0x0b]);
    header.extend(&count);
    header.push(0);
    header.extend(blocks.iter().flat_map(|block| block.coder));
    header.push(0x0c);
    header.extend(blocks.iter().flat_map(|block| number(usize::try_from(block.unpacked).unwrap())));
    header.extend([0, 0, 0x05]);
    header.extend(&count);
    let names: Vec<u8> = blocks.iter().flat_map(|block| block.path.encode_utf16().chain([0])).flat_map(u16::to_le_bytes).collect();
    header.push(0x11);
    header.extend(number(names.len() + 1));
    header.push(0);
    header.extend(names);
    header.extend([0, 0]);
    header
}

pub(crate) fn build(blocks: &[Block<'_>]) -> Vec<u8> {
    let packed: Vec<u8> = blocks.iter().flat_map(|block| block.packed).copied().collect();
    archive(&packed, &header(blocks))
}

fn error(archive: &[u8], limits: &Limits) -> Error {
    read(archive, limits).err().expect("the archive is refused")
}

fn data<'a>(members: &'a [Member], path: &str) -> &'a [u8] {
    &members.iter().find(|member| member.path == path).expect("the member is there").data
}

#[test]
fn reads_solid_separate_and_stored_blocks() {
    for archive in [SOLID, SEPARATE] {
        let members = read(archive, &Limits::default()).expect("a valid archive");
        assert_eq!(members.len(), 4, "folder entries are left out");
        assert_eq!(data(&members, "assemblies/content/0000/bricks.xml"), DESCRIPTION);
        assert_eq!(data(&members, "assemblies/content/0000/bricks.sbsasm"), COMPILED);
        assert_eq!(data(&members, "assemblies/content/0000/icon.png"), ICON);
        assert_eq!(data(&members, "resources/1/empty.txt"), b"");
    }
}

#[test]
fn numbers_take_their_length_from_the_leading_ones_of_the_first_byte() {
    for (bytes, expected) in [
        (&[0x7f][..], 0x7f),
        (&[0x81, 0x02], 0x102),
        (&[0xc1, 0x02, 0x03], 0x1_0302),
        (&[0xfe, 1, 0, 0, 0, 0, 0, 2], 0x02_0000_0000_0001),
        (&[0xff, 1, 0, 0, 0, 0, 0, 0, 0x80], 0x8000_0000_0000_0001),
    ] {
        let mut cursor = Cursor(bytes);
        assert_eq!(cursor.number(), Ok(expected));
        assert!(cursor.0.is_empty());
    }
    assert_eq!(Cursor(&[0xc1, 0x02]).number(), Err(Error::Truncated));
}

#[test]
fn a_cut_archive_is_refused_at_every_length() {
    for archive in [SOLID, SEPARATE] {
        for length in 0..archive.len() {
            assert!(read(&archive[..length], &Limits::default()).is_err(), "{length} bytes of {}", archive.len());
        }
    }
}

#[test]
fn a_changed_header_with_matching_checksums_stays_inside_the_limits() {
    let limits = Limits { unpacked_bytes: 1 << 16, entries: 64, ..Limits::default() };
    let blocks = [stored("assemblies/a.xml", b"first"), Block { path: "b", coder: LZMA2, packed: &[1, 0, 1, b'h', b'i', 0], unpacked: 2 }];
    let packed: Vec<u8> = blocks.iter().flat_map(|block| block.packed).copied().collect();
    let plain = header(&blocks);
    for index in 0..plain.len() {
        for value in [0x00, 0x01, 0x7f, 0x80, 0xff, plain[index] ^ 0x01, plain[index] ^ 0x10] {
            let mut changed = plain.clone();
            changed[index] = value;
            if let Ok(members) = read(&archive(&packed, &changed), &limits) {
                assert!(members.iter().map(|member| member.data.len() as u64).sum::<u64>() <= limits.unpacked_bytes);
            }
        }
    }
}

#[test]
fn damaged_data_is_refused() {
    // The first packed byte after the 32 bytes of the start header.
    for archive in [SOLID, SEPARATE] {
        let mut changed = archive.to_vec();
        changed[60] ^= 0x40;
        assert!(matches!(error(&changed, &Limits::default()), Error::Checksum(_) | Error::Damaged(_)));
    }
    let at = SEPARATE.windows(COMPILED.len()).position(|window| window == COMPILED).expect("the stored block");
    let mut changed = SEPARATE.to_vec();
    changed[at] ^= 1;
    assert_eq!(error(&changed, &Limits::default()), Error::Checksum("assemblies/content/0000/bricks.sbsasm".into()));
}

fn solid_with_checksums(data: &[u8], packed: &[u8], unpacked: &[u8]) -> Vec<u8> {
    let header = [
        &[0x01, 0x04, 0x06, 0, 1, 0x09, 5][..],
        packed,
        &[0, 0x07, 0x0b, 1, 0],
        STORED,
        &[0x0c, 5],
        unpacked,
        // Two files of two and three bytes, without checksums, named `a` and `b`.
        &[0, 0x08, 0x0d, 2, 0x09, 2, 0, 0, 0x05, 2, 0x11, 9, 0, b'a', 0, 0, 0, b'b', 0, 0, 0, 0, 0],
    ];
    archive(data, &header.concat())
}

#[test]
fn checksums_of_a_whole_block_are_checked() {
    let good: &[u8] = b"12345";
    let bad: &[u8] = b"12346";
    let checksum = [&[0x0a, 1][..], &crc(good)].concat();
    for (packed, unpacked) in [(&[][..], &[][..]), (&checksum[..], &[][..]), (&[][..], &checksum[..])] {
        let members = read(&solid_with_checksums(good, packed, unpacked), &Limits::default()).expect("a valid archive");
        assert_eq!((data(&members, "a"), data(&members, "b")), (&b"12"[..], &b"345"[..]));
        let damaged = read(&solid_with_checksums(bad, packed, unpacked), &Limits::default());
        assert_eq!(damaged.is_err(), !(packed.is_empty() && unpacked.is_empty()));
    }
}

#[test]
fn repeated_packed_checksums_are_refused() {
    let bytes = b"12345";
    // The first section defines no checksums, and the second would pass on its own.
    let checksums = [&[0x0a, 0, 0, 0x0a, 1][..], &crc(bytes)].concat();
    let archive = solid_with_checksums(bytes, &checksums, &[]);
    assert!(matches!(error(&archive, &Limits::default()), Error::Invalid(_)));
}

#[test]
fn repeated_unpacked_checksums_are_refused() {
    let bytes = b"12345";
    let checksums = [&[0x0a, 0, 0, 0x0a, 1][..], &crc(bytes)].concat();
    let archive = solid_with_checksums(bytes, &[], &checksums);
    assert!(matches!(error(&archive, &Limits::default()), Error::Invalid(_)));
}

#[test]
fn deletion_markers_are_refused() {
    let build = |anti| {
        let header = [
            &[0x01, 0x04, 0x06, 0, 1, 0x09, 1, 0, 0x07, 0x0b, 1, 0][..],
            STORED,
            &[0x0c, 1, 0, 0, 0x05, 2, 0x11, 9, 0, b'a', 0, 0, 0, b'b', 0, 0, 0],
            // Only `b` takes no stream, so the first bit of the deletion list applies to it.
            &[0x0e, 1, 0x40, 0x0f, 1, 0x80, 0x10, 1, anti, 0, 0],
        ];
        archive(b"x", &header.concat())
    };
    let members = read(&build(0), &Limits::default()).expect("no deletion markers");
    assert_eq!((data(&members, "a"), data(&members, "b")), (&b"x"[..], &b""[..]));
    assert_eq!(error(&build(0x80), &Limits::default()), Error::Unsupported("deletion markers".into()));
}

#[test]
fn a_packed_header_over_its_unpacked_limit_is_refused() {
    let header = [&[0x17, 0x06, 0, 1, 0x09, 2, 0, 0x07, 0x0b, 1, 0][..], STORED, &[0x0c], &number(usize::try_from(MAX_HEADER + 1).unwrap()), &[0, 0]];
    let archive = archive(&[0x01, 0], &header.concat());
    assert_eq!(error(&archive, &Limits::default()), Error::TooLarge { what: "the archive header", limit: MAX_HEADER });
}

#[test]
fn a_packed_header_with_two_streams_is_refused() {
    let header = [&[0x17, 0x06, 0, 1, 0x09, 2, 0, 0x07, 0x0b, 1, 0][..], STORED, &[0x0c, 2, 0, 0x08, 0x0d, 2, 0x09, 1, 0, 0]];
    let archive = archive(&[0x01, 0], &header.concat());
    assert_eq!(error(&archive, &Limits::default()), Error::Invalid("a packed archive header must be one stream"));
}

#[test]
fn a_folder_with_data_and_no_files_is_refused() {
    let header = [
        &[0x01, 0x04, 0x06, 0, 1, 0x09, 1][..],
        &[0, 0x07, 0x0b, 1, 0],
        STORED,
        &[0x0c, 1],
        // Zero data streams in the folder and zero files in the archive.
        &[0, 0x08, 0x0d, 0, 0, 0, 0x05, 0, 0, 0],
    ];
    let archive = archive(b"x", &header.concat());
    assert_eq!(error(&archive, &Limits::default()), Error::Invalid("a folder unpacks to more data than it declares"));
}

#[test]
fn a_block_that_does_not_match_its_size_is_refused() {
    let packed: &[u8] = &[1, 0, 1, b'h', b'i', 0];
    let block = |unpacked| build(&[Block { path: "a", coder: LZMA2, packed, unpacked }]);
    assert_eq!(read(&block(2), &Limits::default()).expect("the right size")[0].data, b"hi");
    assert!(matches!(error(&block(1), &Limits::default()), Error::Invalid(_)));
    assert!(read(&block(3), &Limits::default()).is_err());
    assert!(matches!(error(&block(0), &Limits::default()), Error::Invalid(_)));
    let trailing = build(&[Block { path: "a", coder: LZMA2, packed: &[1, 0, 1, b'h', b'i', 0, 7], unpacked: 2 }]);
    assert_eq!(error(&trailing, &Limits::default()), Error::Invalid("a folder has data after its end"));
    let short = build(&[Block { path: "a", coder: STORED, packed: b"hi", unpacked: 1 }]);
    assert!(matches!(error(&short, &Limits::default()), Error::Invalid(_)));
    // The third byte would be the first one of the archive header.
    let overlapping = archive(b"hi", &header(&[stored("a", b"hi!")]));
    assert_eq!(error(&overlapping, &Limits::default()), Error::Truncated);
}

#[test]
fn limits_apply_before_the_data_is_unpacked() {
    let with = |change: fn(&mut Limits)| {
        let mut limits = Limits::default();
        change(&mut limits);
        limits
    };
    let two = build(&[stored("a", b"12345"), stored("b", b"67890")]);
    assert_eq!(read(&two, &with(|limits| limits.unpacked_bytes = 10)).expect("at the limit").len(), 2);
    assert!(matches!(error(&two, &with(|limits| limits.unpacked_bytes = 9)), Error::TooLarge { limit: 9, .. }));
    assert!(matches!(error(&two, &with(|limits| limits.entries = 1)), Error::TooLarge { limit: 1, .. }));
    assert!(matches!(error(&two, &with(|limits| limits.archive_bytes = 40)), Error::TooLarge { limit: 40, .. }));

    let xml = build(&[stored("assemblies/a.xml", b"12345"), stored("b.xml", b"1234567")]);
    assert!(read(&xml, &with(|limits| limits.description_bytes = 5)).is_ok());
    assert!(matches!(error(&xml, &with(|limits| limits.description_bytes = 4)), Error::TooLarge { limit: 4, .. }));

    // Five packed bytes that claim to unpack to one byte more than the limit, and to the limit.
    let zeros = |unpacked| build(&[Block { path: "a", coder: LZMA2, packed: &[1, 0, 0, 0, 0], unpacked }]);
    let limits = with(|limits| limits.expansion = 1 << 20);
    assert_eq!(error(&zeros((5 << 20) + 1), &limits), Error::Expansion { limit: 1 << 20 });
    assert_eq!(error(&zeros(5 << 20), &limits), Error::Truncated);
}

#[test]
fn a_false_file_count_reserves_no_memory() {
    let limits = Limits { entries: usize::MAX, ..Limits::default() };
    let header = [&[0x01, 0x05][..], &number(usize::MAX), &[0, 0]].concat();
    assert_eq!(error(&archive(b"", &header), &limits), Error::Truncated);
}

#[test]
fn unsafe_and_repeated_paths_are_refused() {
    for path in ["../a", "/a", "a//b", "a/./b", "C:a", "a\\b", ""] {
        assert!(matches!(error(&build(&[stored(path, b"1")]), &Limits::default()), Error::Invalid(_)), "{path:?}");
    }
    assert!(matches!(error(&build(&[stored("a", b"1"), stored("a", b"2")]), &Limits::default()), Error::Invalid(_)));
}

#[test]
fn encryption_and_filters_are_named_as_unsupported() {
    let one = |coder: &[u8]| build(&[Block { path: "a", coder, packed: b"12", unpacked: 2 }]);
    assert_eq!(error(&one(&[1, 0x04, 0x06, 0xf1, 0x07, 0x01]), &Limits::default()), Error::Unsupported("encryption".into()));
    // The x86 filter, alone and as the first of two coders.
    assert!(matches!(error(&one(&[1, 0x04, 0x03, 0x03, 0x01, 0x03]), &Limits::default()), Error::Unsupported(_)));
    assert!(matches!(error(&one(&[2, 0x04, 0x03, 0x03, 0x01, 0x03]), &Limits::default()), Error::Unsupported(_)));
    // LZMA2 with a dictionary size that the format does not define.
    assert!(matches!(error(&one(&[1, 0x21, 0x21, 1, 41]), &Limits::default()), Error::Invalid(_)));
}
