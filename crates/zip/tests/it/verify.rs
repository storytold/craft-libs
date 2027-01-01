//! `SeekableArchive::verify`: one fault in any entry refuses the archive.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::io::{Cursor, Write};
use std::ops::ControlFlow;

use craft_zip::{Compression, Error, SeekableArchive, SeekableLimits, Writer};

const LOCAL: &[u8] = b"PK\x03\x04";
const CENTRAL: &[u8] = b"PK\x01\x02";
const ROOMY: u64 = 1 << 20;

fn open(bytes: &[u8]) -> SeekableArchive<Cursor<&[u8]>> {
    let limits = SeekableLimits { max_entries: 100, max_metadata_bytes: 1 << 16, max_total_bytes: ROOMY };
    SeekableArchive::open(Cursor::new(bytes), limits).unwrap()
}

fn verify(bytes: &[u8]) -> Result<(), Error> {
    let done = open(bytes).verify(ROOMY, |_, _| ControlFlow::Continue(()))?;
    assert!(done.is_continue(), "nothing stopped the check");
    Ok(())
}

/// Where the `n`th header with the signature `sig` starts.
fn header(bytes: &[u8], sig: &[u8], n: usize) -> usize {
    bytes.windows(4).enumerate().filter(|(_, w)| *w == sig).nth(n).unwrap().0
}

/// An entry the caller wants, and after it one that it would pass over.
fn pack(compression: Compression) -> Vec<u8> {
    let mut w = Writer::new();
    w.add("wanted.cube", &b"0 0 0 1 1 1 ".repeat(40), compression).unwrap();
    w.add("preview.jpg", &b"not looked at by the caller ".repeat(40), compression).unwrap();
    w.finish().unwrap()
}

#[test]
fn an_intact_archive_passes_and_can_still_be_read() {
    for compression in [Compression::Stored, Compression::Deflated] {
        let bytes = pack(compression);
        let mut archive = open(&bytes);
        let mut seen = Vec::new();
        let done = archive.verify(ROOMY, |done, total| {
            seen.push((done, total));
            ControlFlow::Continue(())
        });
        assert_eq!(done, Ok(ControlFlow::Continue(())));
        let total = 40 * (12 + 28);
        assert_eq!((seen[0], *seen.last().unwrap()), ((0, total), (total, total)));
        assert!(seen.is_sorted(), "{seen:?}");
        assert_eq!(archive.budget().used(), 0, "nothing was kept");
        assert_eq!(archive.read("wanted.cube", ROOMY).unwrap().unwrap().len(), 480);
    }
}

/// Every damage is done to the entry the caller would never read, which stays readable otherwise.
#[test]
fn damage_in_an_entry_the_caller_ignores_refuses_the_archive() {
    type Damage = fn(&mut [u8]);
    // Offsets of a field in the local and in the central header (APPNOTE 4.3.7 and 4.3.12).
    const CRC: (usize, usize) = (14, 16);
    const SIZE: (usize, usize) = (22, 24);
    fn flip(bytes: &mut [u8], local: Option<usize>, central: Option<usize>) {
        let (l, c) = (header(bytes, LOCAL, 1), header(bytes, CENTRAL, 1));
        for at in local.map(|o| l + o).into_iter().chain(central.map(|o| c + o)) {
            bytes[at] ^= 1;
        }
    }
    /// Declare `by` more bytes than there are, in both headers.
    fn resize(bytes: &mut [u8], by: i32) {
        for at in [header(bytes, LOCAL, 1) + SIZE.0, header(bytes, CENTRAL, 1) + SIZE.1] {
            let size = u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
            bytes[at..at + 4].copy_from_slice(&size.checked_add_signed(by).unwrap().to_le_bytes());
        }
    }
    let damages: [(&str, Damage); 9] = [
        ("a data byte", |b| flip(b, Some(30 + 11 + 5), None)),
        ("the checksum in both headers", |b| flip(b, Some(CRC.0), Some(CRC.1))),
        ("the checksum in the local header", |b| flip(b, Some(CRC.0), None)),
        ("the checksum in the central header", |b| flip(b, None, Some(CRC.1))),
        ("a longer length in both headers", |b| resize(b, 1)),
        ("a shorter length in both headers", |b| resize(b, -1)),
        ("the length in the local header", |b| flip(b, Some(SIZE.0), None)),
        ("the name in the local header", |b| flip(b, Some(30), None)),
        ("the method in the local header", |b| flip(b, Some(8), None)),
    ];
    for compression in [Compression::Stored, Compression::Deflated] {
        for (what, damage) in damages {
            let mut bytes = pack(compression);
            damage(&mut bytes);
            let error = verify(&bytes).expect_err(what);
            assert!(!error.is_limit(), "{what}: {error}");
            assert!(open(&bytes).read("wanted.cube", ROOMY).unwrap().is_some(), "{what}: a plain read does not notice");
        }
    }
}

#[test]
fn an_entry_that_cannot_be_checked_refuses_the_archive() {
    // Bit 0 of the flags is encryption; 99 is a method no reader here decodes.
    let mut empty = Writer::new();
    empty.add("wanted.cube", b"0 0 0", Compression::Stored).unwrap();
    empty.add("preview.jpg", b"", Compression::Stored).unwrap();
    for (size, intact) in [("full", pack(Compression::Stored)), ("empty", empty.finish().unwrap())] {
        for (what, local, central, value) in [("encrypted", 6, 8, 1), ("unknown method", 8, 10, 99)] {
            let mut bytes = intact.clone();
            let (l, c) = (header(&bytes, LOCAL, 1), header(&bytes, CENTRAL, 1));
            (bytes[l + local], bytes[c + central]) = (value, value);
            assert!(matches!(verify(&bytes), Err(Error::Entry { name, .. }) if name == "preview.jpg"), "{size}, {what}");
        }
    }
}

#[test]
fn entries_that_share_a_name_or_their_data_refuse_the_archive() {
    let mut twice = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default();
    for name in ["notes.txt", "notes.tx2"] {
        twice.start_file(name, options).unwrap();
        twice.write_all(b"text").unwrap();
    }
    let mut twice = twice.finish().unwrap().into_inner();
    let at: Vec<usize> = twice.windows(9).enumerate().filter(|(_, w)| *w == b"notes.tx2").map(|(at, _)| at).collect();
    for at in at {
        twice[at + 8] = b't';
    }
    assert!(verify(&twice).is_err());

    let mut shared = zip::ZipWriter::new(Cursor::new(Vec::new()));
    shared.start_file("first", options).unwrap();
    shared.write_all(b"payload").unwrap();
    shared.shallow_copy_file("first", "alias").unwrap();
    assert!(verify(&shared.finish().unwrap().into_inner()).is_err());
}

/// A name that reads refuse to give out does not hide its entry from the check.
#[test]
fn an_entry_with_an_unsafe_name_is_checked_too() {
    let mut w = zip::ZipWriter::new(Cursor::new(Vec::new()));
    w.start_file("../out.txt", zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored)).unwrap();
    w.write_all(b"content").unwrap();
    let mut bytes = w.finish().unwrap().into_inner();
    verify(&bytes).unwrap();
    let data = bytes.windows(7).position(|w| w == b"content").unwrap();
    bytes[data] ^= 1;
    assert!(matches!(verify(&bytes), Err(Error::Entry { name, .. }) if name == "../out.txt"));
}

/// Shapes ordinary writers produce: lengths and checksum after the data, and an empty folder marked as
/// deflated with nothing stored.
#[test]
fn streamed_and_empty_deflated_entries_pass() {
    for zip64 in [false, true] {
        let mut streamed = zip::ZipWriter::new_stream(Vec::new());
        let options = zip::write::SimpleFileOptions::default().large_file(zip64);
        streamed.add_directory("folder", options).unwrap();
        streamed.start_file("empty.txt", options).unwrap();
        streamed.start_file("stream.txt", options).unwrap();
        streamed.write_all(b"stream content").unwrap();
        verify(&streamed.finish().unwrap().into_inner()).unwrap();
    }

    let mut w = Writer::new();
    w.add("empty", b"", Compression::Stored).unwrap();
    let mut bytes = w.finish().unwrap();
    let (l, c) = (header(&bytes, LOCAL, 0), header(&bytes, CENTRAL, 0));
    (bytes[l + 8], bytes[c + 10]) = (8, 8);
    verify(&bytes).unwrap();
}

/// The data descriptor of a streamed entry, in each form a writer can use.
#[derive(Clone, Copy, Debug)]
struct Form {
    signed: bool,
    /// Lengths of eight bytes.
    long: bool,
    /// The local header has the ZIP64 field, which announces lengths of eight bytes.
    announced: bool,
}

const FORMS: [Form; 6] = [
    Form { signed: true, long: false, announced: false },
    Form { signed: false, long: false, announced: false },
    Form { signed: true, long: true, announced: true },
    Form { signed: false, long: true, announced: true },
    // Writers that stream do not know in time that an entry needs the long form.
    Form { signed: true, long: true, announced: false },
    Form { signed: false, long: true, announced: false },
];

/// The stored entries `wanted.cube` and `preview.jpg`, streamed. The descriptor of each goes through `edit`
/// with the entry's position, and what that leaves is written.
fn streamed(form: Form, content: &[u8], edit: impl Fn(usize, &mut Vec<u8>)) -> Vec<u8> {
    let mut plain = Writer::new();
    plain.add("a", content, Compression::Stored).unwrap();
    let plain = plain.finish().unwrap();
    let crc = &plain[14..18];
    let size = u32::try_from(content.len()).unwrap();

    let (mut out, mut directory) = (Vec::new(), Vec::new());
    for (n, name) in ["wanted.cube", "preview.jpg"].into_iter().enumerate() {
        let start = u32::try_from(out.len()).unwrap().to_le_bytes();
        // Version 4.5, bit 3 of the flags, stored, no time, and 1 January 1980.
        let common = [45, 0, 8, 0, 0, 0, 0, 0, 0x21, 0];
        let (pending, extra) = if form.announced { ([0xFF; 8], [&[1, 0, 16, 0][..], &[0; 16]].concat()) } else { ([0; 8], Vec::new()) };
        let lengths = [u8::try_from(name.len()).unwrap(), 0, u8::try_from(extra.len()).unwrap(), 0];
        out.extend([LOCAL, &common, &[0; 4], &pending, &lengths, name.as_bytes(), &extra, content].concat());

        let long = u64::from(size).to_le_bytes();
        let width = if form.long { &long[..] } else { &long[..4] };
        let mut descriptor = [if form.signed { &b"PK\x07\x08"[..] } else { &[] }, crc, width, width].concat();
        edit(n, &mut descriptor);
        out.extend(descriptor);

        let size = size.to_le_bytes();
        directory.extend([CENTRAL, &[45, 0], &common, crc, &size, &size, &[lengths[0], 0], &[0; 12], &start, name.as_bytes()].concat());
    }
    let (at, len) = (u32::try_from(out.len()).unwrap().to_le_bytes(), u32::try_from(directory.len()).unwrap().to_le_bytes());
    out.extend([&directory[..], b"PK\x05\x06", &[0, 0, 0, 0, 2, 0, 2, 0], &len, &at, &[0, 0]].concat());
    out
}

#[test]
fn a_streamed_entry_passes_with_every_form_of_descriptor() {
    for form in FORMS {
        for content in [&b"0 0 0 1 1 1"[..], b""] {
            // Nothing after the descriptor, an aligned next header, and a block before the directory.
            for after in [0, 3, 8, 500] {
                // An empty entry has to announce the long form, or end with the short one: see below.
                if content.is_empty() && !form.announced && (form.long || after > 0) {
                    continue;
                }
                let bytes = streamed(form, content, |_, descriptor| descriptor.extend(vec![0; after]));
                verify(&bytes).unwrap_or_else(|e| panic!("{form:?}, {} bytes, {after} after: {e}", content.len()));
            }
        }
    }
}

/// The data and both headers stay intact, so only the descriptor tells that the archive is damaged.
#[test]
fn a_damaged_or_missing_descriptor_refuses_the_archive() {
    for form in FORMS {
        let whole = if form.signed { 4 } else { 0 } + if form.long { 20 } else { 12 };
        for entry in [0, 1] {
            let refused = |what: &str, edit: &dyn Fn(&mut Vec<u8>)| {
                let bytes = streamed(form, b"0 0 0 1 1 1", |n, descriptor| {
                    if n == entry {
                        edit(descriptor);
                    }
                });
                let name = ["wanted.cube", "preview.jpg"][entry];
                assert!(matches!(verify(&bytes), Err(Error::Entry { name: at, .. }) if at == name), "{form:?}, {name}: {what}");
                assert!(open(&bytes).read(name, ROOMY).unwrap().is_some(), "{form:?}, {name}: a plain read does not notice {what}");
            };
            for at in 0..whole {
                refused(&format!("byte {at} changed"), &|d| d[at] ^= 1);
                refused(&format!("only {at} bytes left"), &|d| d.truncate(at));
            }
        }
    }
}

/// With no lengths to tell them apart, the short form reads as the start of the long one. The ZIP64 field of
/// the local header decides, so damage in the second half is noticed.
#[test]
fn an_empty_entry_announced_as_zip64_needs_the_long_descriptor() {
    for form in FORMS.into_iter().filter(|form| form.announced) {
        let whole = if form.signed { 24 } else { 20 };
        for at in 0..whole {
            let bytes = streamed(form, b"", |n, descriptor| descriptor[at] ^= u8::from(n == 1));
            assert!(matches!(verify(&bytes), Err(Error::Entry { name, .. }) if name == "preview.jpg"), "{form:?}, byte {at}");
        }
    }
}

/// Without that field, a short descriptor is also the start of a long one. Whatever follows it refuses the
/// archive: the intact rest of a long one, a damaged one, padding or a signature block.
#[test]
fn an_empty_entry_not_announced_as_zip64_refuses_bytes_after_a_short_descriptor() {
    for form in FORMS.into_iter().filter(|form| !form.announced) {
        let short = if form.signed { 16 } else { 12 };
        let check = |after: usize, damaged: Option<usize>| {
            verify(&streamed(form, b"", |n, descriptor| {
                if n == 1 {
                    descriptor.resize(short + after, 0);
                    if let Some(at) = damaged {
                        descriptor[at] ^= 1;
                    }
                } else {
                    descriptor.truncate(short);
                }
            }))
        };
        check(0, None).unwrap_or_else(|e| panic!("{form:?}, the short form alone: {e}"));
        for after in [1, 3, 7, 8, 9, 500] {
            for damaged in [None, Some(0), Some(short - 1), Some(short), Some(short + after - 1)] {
                let refused = matches!(check(after, damaged), Err(Error::Entry { name, .. }) if name == "preview.jpg");
                assert!(refused, "{form:?}, {after} bytes after it, damaged at {damaged:?}");
            }
        }
    }
}

#[test]
fn the_total_is_limited_before_anything_is_unpacked() {
    let bytes = pack(Compression::Deflated);
    let mut archive = open(&bytes);
    let total = 40 * (12 + 28);
    let error = archive.verify(total - 1, |_, _| panic!("nothing is unpacked")).unwrap_err();
    assert!(error.is_limit() && matches!(error, Error::BudgetSpent { ref name, .. } if name == "preview.jpg"), "{error:?}");
    assert_eq!(archive.verify(total, |_, _| ControlFlow::Continue(())), Ok(ControlFlow::Continue(())));
}

#[test]
fn the_caller_can_stop_the_check() {
    let bytes = pack(Compression::Stored);
    for stop_at in [0, 1] {
        let mut calls = 0;
        let done = open(&bytes).verify(ROOMY, |done, _| {
            calls += 1;
            if done >= stop_at { ControlFlow::Break(()) } else { ControlFlow::Continue(()) }
        });
        assert_eq!((done, calls), (Ok(ControlFlow::Break(())), stop_at + 1));
    }
}
