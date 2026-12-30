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
    let mut streamed = zip::ZipWriter::new_stream(Vec::new());
    streamed.start_file("stream.txt", zip::write::SimpleFileOptions::default()).unwrap();
    streamed.write_all(b"stream content").unwrap();
    verify(&streamed.finish().unwrap().into_inner()).unwrap();

    let mut w = Writer::new();
    w.add("empty", b"", Compression::Stored).unwrap();
    let mut bytes = w.finish().unwrap();
    let (l, c) = (header(&bytes, LOCAL, 0), header(&bytes, CENTRAL, 0));
    (bytes[l + 8], bytes[c + 10]) = (8, 8);
    verify(&bytes).unwrap();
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
