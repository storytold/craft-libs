//! `SeekableArchive::verify` and `verify_into`: one fault in any entry refuses the archive.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::io::{Cursor, Write};
use std::ops::ControlFlow;

use craft_zip::{Archive, Compression, Error, Limits, OfferedEntry, SeekableArchive, SeekableLimits, VerifySink, Writer};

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

/// A DEFLATE block that stores `data` as it is (RFC 1951, 3.2.4).
fn stored_block(last: bool, data: &[u8]) -> Vec<u8> {
    let len = u16::try_from(data.len()).unwrap();
    [&[u8::from(last)][..], &len.to_le_bytes(), &(!len).to_le_bytes(), data].concat()
}

/// The stored entry `wanted.cube`, and after it `preview.jpg`, which declares to be deflated, to unpack to
/// `content`, and to have all of `data` as its compressed data.
fn deflated(data: &[u8], content: &[u8]) -> Vec<u8> {
    let mut plain = Writer::new();
    plain.add("a", content, Compression::Stored).unwrap();
    let plain = plain.finish().unwrap();

    let mut w = Writer::new();
    w.add("wanted.cube", b"0 0 0", Compression::Stored).unwrap();
    w.add("preview.jpg", data, Compression::Stored).unwrap();
    let mut bytes = w.finish().unwrap();
    // The method, the checksum and the unpacked length in the local and in the central header.
    for (at, method, crc, size) in [(header(&bytes, LOCAL, 1), 8, 14, 22), (header(&bytes, CENTRAL, 1), 10, 16, 24)] {
        bytes[at + method] = 8;
        bytes[at + crc..at + crc + 4].copy_from_slice(&plain[14..18]);
        bytes[at + size..at + size + 4].copy_from_slice(&plain[22..26]);
    }
    bytes
}

/// The length and the checksum of the unpacked bytes are right in each of these, so a plain read passes.
#[test]
fn a_deflate_stream_must_end_where_the_compressed_data_ends() {
    let text = b"0 0 0 1 1 1 ".repeat(40);
    let mut w = Writer::new();
    w.add("a", &text, Compression::Deflated).unwrap();
    let packed = w.finish().unwrap();
    let len = usize::try_from(u32::from_le_bytes(packed[18..22].try_into().unwrap())).unwrap();
    let coded = &packed[31..31 + len];

    // An empty stream, one stored block, and coded blocks.
    let mut streams = vec![(vec![3, 0], Vec::new()), (stored_block(true, b"text"), b"text".to_vec()), (coded.to_vec(), text.clone())];
    // Streams that end around the 8 KiB in which the data is read.
    for end in 8192 - 9..=8192 + 9 {
        let filler = content(end - len - 5);
        streams.push(([stored_block(false, &filler), coded.to_vec()].concat(), [filler, text.clone()].concat()));
    }
    for (stream, content) in streams {
        let end = stream.len();
        assert_eq!(verify(&deflated(&stream, &content)), Ok(()), "a stream of {end} bytes");

        // One byte, a second stream, and more than is read at once.
        for after in [&[0][..], &[3, 0], &[0x55; 20_000]] {
            let bytes = deflated(&[&stream[..], after].concat(), &content);
            assert_eq!(open(&bytes).read("preview.jpg", ROOMY).unwrap().as_ref(), Some(&content), "a plain read does not notice");
            let mut sink = Recorder::new(|_| true);
            let result = open(&bytes).verify_into(ROOMY, &mut sink);
            let Err(Failure::Archive(Error::Entry { name, msg })) = result else { panic!("{} bytes after {end}: {result:?}", after.len()) };
            assert!(name == "preview.jpg" && msg.contains(&format!("ends after {end} bytes")), "{name}: {msg}");
            // The first read of an empty stream already finds its end, so that entry is not offered.
            let offered = if content.is_empty() { 1 } else { 2 };
            assert_eq!(sink.names(), [("wanted.cube", true), ("preview.jpg", false)][..offered]);
        }
    }

    // All the bytes are there, and the block that says it is the last one is not.
    let result = verify(&deflated(&stored_block(false, b"text"), b"text"));
    assert!(matches!(&result, Err(Error::Entry { name, .. }) if name == "preview.jpg"), "{result:?}");
}

/// Two entries named `notes.txt`.
fn twice() -> Vec<u8> {
    let mut twice = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for name in ["notes.txt", "notes.tx2"] {
        twice.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
        twice.write_all(b"text").unwrap();
    }
    let mut twice = twice.finish().unwrap().into_inner();
    let at: Vec<usize> = twice.windows(9).enumerate().filter(|(_, w)| *w == b"notes.tx2").map(|(at, _)| at).collect();
    for at in at {
        twice[at + 8] = b't';
    }
    twice
}

#[test]
fn entries_that_share_a_name_or_their_data_refuse_the_archive() {
    assert!(verify(&twice()).is_err());

    let options = zip::write::SimpleFileOptions::default();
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
    assert_eq!(open(&bytes).read("empty", 0), Ok(Some(Vec::new())));
    let limits = Limits { max_entries: 1, max_total_bytes: 0 };
    assert_eq!(Archive::open(&bytes, limits).unwrap().read("empty", 0), Ok(Some(Vec::new())));

    // A checksum that is not the one of no bytes.
    bytes[c + 16] = 1;
    assert!(open(&bytes).read("empty", 0).is_err());
    assert!(Archive::open(&bytes, limits).unwrap().read("empty", 0).is_err());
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

/// The most bytes a sink gets at once.
const BLOCK: usize = 64 * 1024;

#[derive(Debug, PartialEq)]
enum Failure {
    Archive(Error),
    /// The sink itself gave up.
    Stopped,
}

impl From<Error> for Failure {
    fn from(error: Error) -> Self {
        Self::Archive(error)
    }
}

/// What a sink got of one entry.
#[derive(Debug, PartialEq)]
struct Taken {
    name: String,
    index: usize,
    size: u64,
    is_dir: bool,
    data: Vec<u8>,
    ended: bool,
}

/// Takes the entries that `wants` picks by name, and gives up at the call number `stop_at`.
struct Recorder {
    wants: fn(&str) -> bool,
    stop_at: usize,
    calls: Vec<&'static str>,
    offered: Vec<String>,
    taken: Vec<Taken>,
    blocks: Vec<usize>,
    progress: Vec<(u64, u64)>,
}

impl Recorder {
    fn new(wants: fn(&str) -> bool) -> Self {
        Self { wants, stop_at: usize::MAX, calls: Vec::new(), offered: Vec::new(), taken: Vec::new(), blocks: Vec::new(), progress: Vec::new() }
    }

    fn call(&mut self, what: &'static str) -> Result<(), Failure> {
        self.calls.push(what);
        if self.calls.len() > self.stop_at { Err(Failure::Stopped) } else { Ok(()) }
    }

    /// The names of the entries taken, and whether each was ended.
    fn names(&self) -> Vec<(&str, bool)> {
        self.taken.iter().map(|t| (t.name.as_str(), t.ended)).collect()
    }
}

impl VerifySink for Recorder {
    type Error = Failure;

    fn progress(&mut self, done: u64, total: u64) -> Result<(), Failure> {
        self.progress.push((done, total));
        self.call("progress")
    }

    fn begin(&mut self, entry: &OfferedEntry<'_>) -> Result<bool, Failure> {
        self.call("begin")?;
        self.offered.push(entry.name.to_owned());
        let wanted = (self.wants)(entry.name);
        if wanted {
            let (name, index, size, is_dir) = (entry.name.to_owned(), entry.index, entry.size, entry.is_dir);
            self.taken.push(Taken { name, index, size, is_dir, data: Vec::new(), ended: false });
        }
        Ok(wanted)
    }

    fn block(&mut self, bytes: &[u8]) -> Result<(), Failure> {
        self.call("block")?;
        self.blocks.push(bytes.len());
        self.taken.last_mut().unwrap().data.extend_from_slice(bytes);
        Ok(())
    }

    fn end(&mut self) -> Result<(), Failure> {
        self.call("end")?;
        self.taken.last_mut().unwrap().ended = true;
        Ok(())
    }
}

fn is_table(name: &str) -> bool {
    name.ends_with(".cube")
}

/// Bytes that do not repeat with the length of a block.
fn content(len: usize) -> Vec<u8> {
    (0..len).map(|i| (i % 251) as u8).collect()
}

#[test]
fn a_sink_gets_the_entries_it_wants_in_blocks() {
    for compression in [Compression::Stored, Compression::Deflated] {
        for len in [1, BLOCK - 1, BLOCK, BLOCK + 1, 3 * BLOCK + 5] {
            let mut w = Writer::new();
            w.add("preview.jpg", &content(BLOCK + 7), compression).unwrap();
            w.add("wanted.cube", &content(len), compression).unwrap();
            w.add("second.cube", b"0 0 0", compression).unwrap();
            let bytes = w.finish().unwrap();

            let (mut archive, mut sink) = (open(&bytes), Recorder::new(is_table));
            assert_eq!(archive.verify_into(ROOMY, &mut sink), Ok(()), "{len} bytes");
            let taken =
                |name: &str, index, data: Vec<u8>| Taken { name: name.to_owned(), index, size: data.len() as u64, is_dir: false, data, ended: true };
            let expected = [taken("wanted.cube", 1, content(len)), taken("second.cube", 2, b"0 0 0".to_vec())];
            assert!(sink.taken == expected, "{len} bytes: {:?}", sink.names());
            assert_eq!(sink.offered, ["preview.jpg", "wanted.cube", "second.cube"]);
            assert!(sink.blocks.iter().all(|n| (1..=BLOCK).contains(n)), "{len} bytes: {:?}", sink.blocks);
            // The entry that is not wanted counts too, and it is longer than one block.
            let total = (BLOCK + 7 + len + 5) as u64;
            assert_eq!((sink.progress[0], *sink.progress.last().unwrap()), ((0, total), (total, total)));
            assert!(sink.progress.windows(2).all(|w| w[0].0 < w[1].0 && w[1].0 - w[0].0 <= BLOCK as u64), "{len} bytes: {:?}", sink.progress);
            assert_eq!(archive.budget().used(), 0, "the limit is the check's own");
        }
    }
}

#[test]
fn entries_without_bytes_are_begun_and_ended() {
    let mut w = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default();
    w.add_directory("folder", options).unwrap();
    w.start_file("empty.txt", options.compression_method(zip::CompressionMethod::Stored)).unwrap();
    // This one holds the two bytes of an empty DEFLATE stream.
    w.start_file("deflated.txt", options.compression_method(zip::CompressionMethod::Deflated)).unwrap();
    let bytes = w.finish().unwrap().into_inner();

    let mut sink = Recorder::new(|_| true);
    assert_eq!(open(&bytes).verify_into(ROOMY, &mut sink), Ok(()));
    assert_eq!(sink.names(), [("folder/", true), ("empty.txt", true), ("deflated.txt", true)]);
    assert_eq!(sink.taken.iter().map(|t| t.is_dir).collect::<Vec<_>>(), [true, false, false]);
    assert!(sink.blocks.is_empty());

    let none = Writer::new().finish().unwrap();
    let mut sink = Recorder::new(|_| true);
    assert_eq!(open(&none).verify_into(ROOMY, &mut sink), Ok(()));
    assert_eq!(sink.calls, ["progress"], "an archive with no entries");
}

/// The sink has the intact entries before the damaged one, and only the result says that it must not use them.
#[test]
fn damage_refuses_the_archive_also_after_data_was_taken() {
    let entry = |bytes: &[u8], wants: fn(&str) -> bool| {
        let mut sink = Recorder::new(wants);
        let error = open(bytes).verify_into(ROOMY, &mut sink).unwrap_err();
        let Failure::Archive(Error::Entry { name, .. }) = error else { panic!("{error:?}") };
        (name, sink)
    };
    for compression in [Compression::Stored, Compression::Deflated] {
        let damaged = |n: usize| {
            let mut bytes = pack(compression);
            // The checksum in both headers: every byte unpacks, and only the comparison at the end fails.
            let (l, c) = (header(&bytes, LOCAL, n) + 14, header(&bytes, CENTRAL, n) + 16);
            bytes[l] ^= 1;
            bytes[c] ^= 1;
            bytes
        };
        let (name, sink) = entry(&damaged(1), is_table);
        assert_eq!((name.as_str(), sink.names()), ("preview.jpg", vec![("wanted.cube", true)]), "not wanted, and last");
        assert_eq!(sink.taken[0].data, b"0 0 0 1 1 1 ".repeat(40));

        let (name, sink) = entry(&damaged(1), |_| true);
        assert_eq!((name.as_str(), sink.names()), ("preview.jpg", vec![("wanted.cube", true), ("preview.jpg", false)]), "wanted, and last");

        let (name, sink) = entry(&damaged(0), |name| name == "preview.jpg");
        assert_eq!((name.as_str(), sink.names()), ("wanted.cube", vec![]), "not wanted, and first");
    }

    // One byte more is declared than there is, and the checksum is that of the bytes there are.
    let mut short = pack(Compression::Deflated);
    for at in [header(&short, LOCAL, 1) + 22, header(&short, CENTRAL, 1) + 24] {
        short[at] += 1;
    }
    let (name, sink) = entry(&short, |_| true);
    assert_eq!((name.as_str(), sink.names()), ("preview.jpg", vec![("wanted.cube", true), ("preview.jpg", false)]), "too short");
    assert_eq!(sink.taken[1].data.len(), 40 * 28);

    // One byte less is declared than there is. The sink must not get more bytes than the entry declares.
    let mut long = pack(Compression::Deflated);
    for at in [header(&long, LOCAL, 1) + 22, header(&long, CENTRAL, 1) + 24] {
        long[at] -= 1;
    }
    let (name, sink) = entry(&long, |_| true);
    assert_eq!((name.as_str(), sink.names()), ("preview.jpg", vec![("wanted.cube", true)]), "too long");

    // The same in an entry of several blocks, where only the last one shows it.
    let declared = 3 * 64 * 1024;
    let mut w = Writer::new();
    w.add("long.bin", &content(declared + 1), Compression::Deflated).unwrap();
    let mut long = w.finish().unwrap();
    for at in [header(&long, LOCAL, 0) + 22, header(&long, CENTRAL, 0) + 24] {
        long[at..at + 4].copy_from_slice(&u32::try_from(declared).unwrap().to_le_bytes());
    }
    let (name, sink) = entry(&long, |_| true);
    assert_eq!((name.as_str(), sink.names()), ("long.bin", vec![("long.bin", false)]), "too long");
    assert!((1..=declared).contains(&sink.taken[0].data.len()), "{:?}", sink.blocks);

    // A descriptor is compared before its entry is offered.
    let bytes = streamed(FORMS[0], b"0 0 0 1 1 1", |n, descriptor| descriptor[5] ^= u8::from(n == 1));
    let (name, sink) = entry(&bytes, |_| true);
    assert_eq!((name.as_str(), sink.names()), ("preview.jpg", vec![("wanted.cube", true)]));
    assert_eq!(sink.offered, ["wanted.cube"]);
}

#[test]
fn an_entry_that_cannot_be_opened_is_not_offered() {
    for compression in [Compression::Stored, Compression::Deflated] {
        for (what, local, central, value) in [("encrypted", 6, 8, 1), ("unknown method", 8, 10, 99)] {
            let mut bytes = pack(compression);
            let (l, c) = (header(&bytes, LOCAL, 1), header(&bytes, CENTRAL, 1));
            (bytes[l + local], bytes[c + central]) = (value, value);
            let mut sink = Recorder::new(|_| true);
            let result = open(&bytes).verify_into(ROOMY, &mut sink);
            assert!(matches!(&result, Err(Failure::Archive(Error::Entry { name, .. })) if name == "preview.jpg"), "{what}: {result:?}");
            assert_eq!(sink.offered, ["wanted.cube"], "{what}");
        }
    }
}

#[test]
fn the_headers_are_checked_before_the_sink_is_called() {
    let mut renamed = pack(Compression::Stored);
    let name = header(&renamed, LOCAL, 1) + 30;
    renamed[name] ^= 1;
    let total = 40 * (12 + 28);
    for (what, bytes, limit) in
        [("a shared name", twice(), ROOMY), ("a local header", renamed, ROOMY), ("the limit", pack(Compression::Stored), total - 1)]
    {
        let mut sink = Recorder::new(|_| true);
        let Err(Failure::Archive(error)) = open(&bytes).verify_into(limit, &mut sink) else { panic!("{what} passed") };
        assert_eq!(error.is_limit(), what == "the limit", "{what}: {error}");
        assert!(sink.calls.is_empty(), "{what}: {:?}", sink.calls);
    }
}

/// An error from any call ends the pass there, and the archive can be used again.
#[test]
fn an_error_of_the_sink_ends_the_pass() {
    let bytes = pack(Compression::Stored);
    let mut archive = open(&bytes);
    let mut whole = Recorder::new(is_table);
    assert_eq!(archive.verify_into(ROOMY, &mut whole), Ok(()));
    for what in ["progress", "begin", "block", "end"] {
        assert!(whole.calls.contains(&what), "{what} is in {:?}", whole.calls);
    }
    for stop_at in 0..whole.calls.len() {
        let mut sink = Recorder { stop_at, ..Recorder::new(is_table) };
        assert_eq!(archive.verify_into(ROOMY, &mut sink), Err(Failure::Stopped), "call {stop_at}");
        assert_eq!(sink.calls, whole.calls[..=stop_at], "nothing is called after the error");
    }
    assert_eq!(archive.read("wanted.cube", ROOMY).unwrap().unwrap().len(), 480);
}

/// Replace the start of the name of the `n`th entry in both headers.
fn rename(bytes: &mut [u8], n: usize, name: &[u8]) {
    for at in [header(bytes, LOCAL, n) + 30, header(bytes, CENTRAL, n) + 46] {
        bytes[at..at + name.len()].copy_from_slice(name);
    }
}

#[test]
fn an_entry_with_an_unsafe_name_is_checked_and_not_offered() {
    let name = b"../view.jpg";
    let mut bytes = pack(Compression::Stored);
    rename(&mut bytes, 1, name);
    let mut sink = Recorder::new(|_| true);
    assert_eq!(open(&bytes).verify_into(ROOMY, &mut sink), Ok(()));
    assert_eq!(sink.offered, ["wanted.cube"]);

    let data = header(&bytes, LOCAL, 1) + 30 + name.len();
    bytes[data] ^= 1;
    let result = open(&bytes).verify_into(ROOMY, &mut Recorder::new(|_| true));
    assert!(matches!(result, Err(Failure::Archive(Error::Entry { .. }))), "{result:?}");
}

/// In code page 437 the byte 0x82 is an e with an acute accent. Bit 11 of the flags claims UTF-8, which that
/// byte alone never is.
#[test]
fn a_name_that_is_not_utf8_is_offered_as_entry_name_returns_it() {
    for utf8 in [0, 8] {
        let mut bytes = pack(Compression::Stored);
        rename(&mut bytes, 1, b"\x82");
        for at in [header(&bytes, LOCAL, 1) + 7, header(&bytes, CENTRAL, 1) + 9] {
            bytes[at] |= utf8;
        }
        let (mut archive, mut sink) = (open(&bytes), Recorder::new(|_| true));
        assert_eq!(archive.verify_into(ROOMY, &mut sink), Ok(()));
        assert_eq!(sink.offered, ["wanted.cube", "\u{e9}review.jpg"]);
        assert_eq!(archive.entry_name(1).unwrap().as_deref(), Some("\u{e9}review.jpg"));
    }
}

/// A sink that stores by name would put one entry over the other.
#[test]
fn names_that_decode_to_the_same_text_are_refused_before_the_sink_is_called() {
    for (names, legacy) in [(["\u{e9}.cube", "x.cube"], 1), (["x.cube", "\u{e9}.cube"], 0)] {
        let mut w = Writer::new();
        for name in names {
            w.add(name, b"0 0 0", Compression::Stored).unwrap();
        }
        let mut bytes = w.finish().unwrap();
        rename(&mut bytes, legacy, b"\x82");
        assert_eq!(verify(&bytes), Ok(()), "the stored names differ");
        let mut sink = Recorder::new(|_| true);
        let result = open(&bytes).verify_into(ROOMY, &mut sink);
        assert!(matches!(&result, Err(Failure::Archive(Error::Entry { name, .. })) if name == "\u{e9}.cube"), "{result:?}");
        assert!(sink.calls.is_empty(), "{:?}", sink.calls);
    }
}
