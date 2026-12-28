//! `.pcraft` bundles read by ranges give what the calls that take the whole file give.

use super::common;

use std::cell::{Cell, RefCell};
use std::io;
use std::ops::Range;

use common::*;
use craft_doc::{ByteSource, Error, Limits, PcraftBundle, RenditionKind, pcraft_document, rendition};

/// A file that notes the ranges read of it, and fails the reads that reach `broken`.
struct Noted {
    bytes: Vec<u8>,
    read: RefCell<Vec<Range<u64>>>,
    broken: Range<u64>,
}

impl Noted {
    fn new(bytes: Vec<u8>) -> Self {
        Self { bytes, read: RefCell::default(), broken: 0..0 }
    }

    /// Where `part` is in the file.
    fn place(&self, part: &[u8]) -> Range<u64> {
        let at = self.bytes.windows(part.len()).position(|w| w == part).unwrap() as u64;
        at..at + part.len() as u64
    }

    fn was_read(&self, part: &[u8]) -> bool {
        let part = self.place(part);
        self.read.borrow().iter().any(|r| r.start < part.end && part.start < r.end)
    }
}

impl ByteSource for Noted {
    fn len(&self) -> u64 {
        self.bytes.len() as u64
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<()> {
        let range = offset..offset + buf.len() as u64;
        if range.start < self.broken.end && self.broken.start < range.end {
            // A reader must not take this kind for a request to try again.
            return Err(io::Error::new(io::ErrorKind::Interrupted, "the drive is gone"));
        }
        self.read.borrow_mut().push(range);
        self.bytes.read_at(offset, buf)
    }
}

/// Bytes that don't compress, larger than the end of the file that opening it reads.
fn noise(seed: u32) -> Vec<u8> {
    let mut x = seed;
    std::iter::repeat_with(|| {
        x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (x >> 24) as u8
    })
    .take(100_000)
    .collect()
}

/// A bundle of two previews, an entry nothing names and a manifest, with 100 KB of other entries at
/// its end. Every second entry is compressed.
fn file(thumb: &[u8], composite: &[u8], unnamed: &[u8]) -> Vec<u8> {
    let layers = format!("[{}]", pcraft_layer("L", true, "Normal", 1.0, raster()));
    let manifest = pcraft_manifest(1, &layers, r#","thumbnail":"thumb.png","composite":"composite/preview.png""#);
    zip(&[
        store("thumb.png", thumb),
        deflated("composite/preview.png", composite),
        store("unnamed", unnamed),
        deflated("manifest.json", manifest.as_bytes()),
        store("end", &noise(9)),
    ])
}

#[test]
fn a_bundle_read_by_ranges_gives_the_same_parts_and_leaves_the_others_out() {
    let (thumb, composite, unnamed) = (noise(1), noise(2), noise(3));
    let source = Noted::new(file(&thumb, &composite, &unnamed));
    let limits = Limits::default();
    let bundle = PcraftBundle::open(&source, &limits, &|| false).unwrap();
    assert!(!source.was_read(&noise(9)), "opening the bundle reads no entry");

    assert_eq!(bundle.document::<serde_json::Value>(), pcraft_document(&source.bytes, &limits));
    assert!(!source.was_read(&thumb) && !source.was_read(&unnamed));
    for kind in [RenditionKind::Thumbnail, RenditionKind::Composite, RenditionKind::Pdf] {
        assert_eq!(bundle.rendition(kind), rendition(&source.bytes, kind, &limits), "{kind:?}");
    }
    assert!(source.was_read(&thumb) && !source.was_read(&unnamed));

    // With a comment after it, the list of entries is looked for in more of the file.
    let mut commented = source.bytes.clone();
    let at = commented.len() - 2;
    commented[at..].copy_from_slice(&9u16.to_le_bytes());
    commented.extend_from_slice(b"a comment");
    let bundle = PcraftBundle::open(&commented, &limits, &|| false).unwrap();
    assert_eq!(bundle.rendition(RenditionKind::Thumbnail).unwrap().unwrap().bytes, thumb);
}

#[test]
fn an_entry_larger_packed_than_unpacked_counts_as_what_is_read_of_it() {
    let composite = noise(2);
    let source = Noted::new(file(b"thumb", &composite, b""));
    let mut limits = Limits::default();
    let read = |limits: &Limits| PcraftBundle::open(&source, limits, &|| false).unwrap().rendition(RenditionKind::Composite);
    limits.max_entry = composite.len() as u64;
    assert!(rendition(&source.bytes, RenditionKind::Composite, &limits).is_ok());
    assert!(matches!(read(&limits), Err(Error::LimitExceeded(_))));
    assert!(!source.was_read(&deflate(&composite)));
    limits.max_entry = deflate(&composite).len() as u64;
    assert_eq!(read(&limits).unwrap().unwrap().bytes, composite);
}

#[test]
fn a_bundle_reports_sizes_from_its_directory() {
    let manifest = pcraft_manifest(1, "[]", "");
    // Compressed, these bytes take more than they are.
    let packed = noise(1);
    let source = Noted::new(zip(&[deflated("manifest.json", manifest.as_bytes()), deflated("tile", &packed)]));
    let bundle = PcraftBundle::open(&source, &Limits::default(), &|| false).unwrap();
    assert_eq!(bundle.manifest_size(), manifest.len() as u64);
    assert_eq!(bundle.directory_size(), (2 * 46 + "manifest.json".len() + "tile".len()) as u64);
    let larger = deflate(&packed).len() - packed.len();
    assert!(larger > 0);
    assert_eq!(bundle.padding(), larger as u64);
}

#[test]
fn a_source_that_cannot_be_read_is_not_a_damaged_document() {
    let gone = || Error::Read("the drive is gone".into());
    let (thumb, composite) = (noise(1), noise(2));
    let mut source = Noted::new(file(&thumb, &composite, b""));
    let limits = Limits::default();
    for (part, kind) in [(thumb, RenditionKind::Thumbnail), (deflate(&composite), RenditionKind::Composite)] {
        source.broken = source.place(&part);
        // Past the entry's first bytes, so the decoder has started.
        source.broken.start += 50_000;
        let bundle = PcraftBundle::open(&source, &limits, &|| false).unwrap();
        assert_eq!(bundle.rendition(kind), Err(gone()));
        assert!(bundle.document::<serde::de::IgnoredAny>().is_ok());
    }
    for at in [0, source.len() - 1] {
        source.broken = at..at + 1;
        assert_eq!(PcraftBundle::open(&source, &limits, &|| false).err(), Some(gone()));
    }
}

#[test]
fn a_bundle_cut_short_or_damaged_gives_the_error_of_the_whole_file() {
    let file = file(b"thumb", b"composite", b"");
    let limits = Limits::default();
    let by_ranges = |bytes: Vec<u8>| {
        let source = Noted::new(bytes);
        PcraftBundle::open(&source, &limits, &|| false).and_then(|b| b.rendition(RenditionKind::Thumbnail)).unwrap_err()
    };
    for cut in [file.len() - 1, file.len() - 30, file.len() / 2, 60] {
        let cut = file[..cut].to_vec();
        let whole = rendition(&cut, RenditionKind::Thumbnail, &limits).unwrap_err();
        // A file without its list of entries is known to be a bundle only from its first entries.
        assert!(matches!(whole, Error::Malformed(_) | Error::Unrecognized), "{whole:?}");
        assert_eq!(by_ranges(cut), whole);
    }
    assert_eq!(by_ranges(b"PK\x03".to_vec()), Error::Unrecognized);
    assert_eq!(by_ranges(vec![]), Error::Unrecognized);
    assert_eq!(by_ranges(zip(&[store("other.json", b"{}")])), Error::Unrecognized);

    // The thumbnail's local header, its place and its data.
    let last = file.len();
    let central = last - 22 - u32::from_le_bytes(file[last - 10..last - 6].try_into().unwrap()) as usize;
    for (at, value) in [(0, 0), (central + 45, 0x7f), (39, b'x')] {
        let mut damaged = file.clone();
        damaged[at] = value;
        let source = Noted::new(damaged.clone());
        let bundle = PcraftBundle::open(&source, &limits, &|| false);
        if at == 0 {
            assert_eq!(bundle.err(), Some(Error::Unrecognized));
            continue;
        }
        let bundle = bundle.unwrap();
        assert_eq!(bundle.rendition(RenditionKind::Thumbnail), rendition(&damaged, RenditionKind::Thumbnail, &limits), "{at}");
        assert!(matches!(bundle.rendition(RenditionKind::Thumbnail), Err(Error::Malformed(_))), "{at}");
        assert!(bundle.rendition(RenditionKind::Composite).is_ok(), "{at}");
    }
}

#[test]
fn a_damaged_list_of_entries_leaves_the_local_headers_to_tell_what_the_file_is() {
    let limits = Limits::default();
    let errors = |bytes: &[u8]| {
        let source = Noted::new(bytes.to_vec());
        let ranges = PcraftBundle::open(&source, &limits, &|| false).err().unwrap();
        assert_eq!(pcraft_document::<serde::de::IgnoredAny>(bytes, &limits).err(), Some(ranges.clone()), "{} bytes", bytes.len());
        ranges
    };
    let with = zip(&[store("a", b"first"), store("manifest.json", b"{}"), store("b", b"")]);
    let without = zip(&[store("a", b"first"), store("manifest.jsox", b"{}"), store("b", b"")]);
    // The name of the second entry ends here.
    let named = (30 + 1 + 5) + 30 + "manifest.json".len();
    for end in 0..with.len() {
        assert_eq!(matches!(errors(&with[..end]), Error::Malformed(_)), end >= named, "{end}");
        assert_eq!(errors(&without[..end]), Error::Unrecognized, "{end}");
    }

    // The size of the first entry is only behind its data, so the walk ends there.
    let mut described = with[..with.len() - 1].to_vec();
    described[6] |= 8;
    assert_eq!(errors(&described), Error::Unrecognized);

    // ZIP64 is refused only for a bundle.
    for (file, bundle) in [(&with, true), (&without, false)] {
        let mut zip64 = file.clone();
        let end = zip64.len() - 22;
        zip64[end + 16..end + 20].copy_from_slice(&u32::MAX.to_le_bytes());
        zip64.splice(end..end, [&b"PK\x06\x07"[..], &[0; 16]].concat());
        assert_eq!(matches!(errors(&zip64), Error::Unsupported(_)), bundle);
    }
}

#[test]
fn a_walk_of_the_local_headers_stops_on_a_failed_read_and_on_a_cancel() {
    let mut bytes = file(&noise(1), &noise(2), b"");
    bytes.pop();
    let mut source = Noted::new(bytes);
    let limits = Limits::default();
    // Canceled after the header of the first entry. A read after it would end the cancel.
    let cancelled = || source.read.borrow().last() == Some(&(0..30));
    assert_eq!(PcraftBundle::open(&source, &limits, &cancelled).err(), Some(Error::Cancelled));

    // The data of an entry is not needed to go past it.
    source.broken = source.place(&noise(1));
    assert_eq!(PcraftBundle::open(&source, &limits, &|| false).err(), rendition(&source.bytes, RenditionKind::Thumbnail, &limits).err());

    // The header of the second entry.
    source.broken = source.place(b"composite/preview.png");
    source.broken.start -= 30;
    assert_eq!(PcraftBundle::open(&source, &limits, &|| false).err(), Some(Error::Read("the drive is gone".into())));
}

#[test]
fn a_walk_of_many_local_headers_takes_few_reads() {
    const SIZE: usize = 3_000_000;
    let limits = Limits::default();
    for data in [0, 600] {
        let mut header = vec![0; 30 + data];
        header[..4].copy_from_slice(b"PK\x03\x04");
        header[18..22].copy_from_slice(&(data as u32).to_le_bytes());
        let mut bytes = header.repeat(SIZE / header.len());
        for (name, bundle) in [("other.json", false), ("manifest.json", true)] {
            // No central directory follows.
            let named = zip(&[store(name, b"{}")]);
            bytes.extend(&named[..30 + name.len() + 2]);
            let source = Noted::new(bytes.clone());
            let error = PcraftBundle::open(&source, &limits, &|| false).err().unwrap();
            assert_eq!(matches!(error, Error::Malformed(_)), bundle, "{data} {error:?}");
            assert_eq!(pcraft_document::<serde::de::IgnoredAny>(&bytes, &limits).err(), Some(error));
            // The file is 46 blocks of 64 KiB. The rest are the smaller first blocks and the end of the file.
            let reads = source.read.borrow().len();
            assert!(reads < 80, "{data}: {reads} reads");
        }
    }
}

#[test]
fn a_walk_past_large_entries_reads_little_of_their_data() {
    const DATA: usize = 100_000;
    let mut large = vec![0; 30 + DATA];
    large[..4].copy_from_slice(b"PK\x03\x04");
    let empty = large[..30].to_vec();
    large[18..22].copy_from_slice(&(DATA as u32).to_le_bytes());
    // No central directory follows the 20 large entries and the 1000 empty ones.
    let source = Noted::new([large.repeat(20), empty.repeat(1000)].concat());
    assert_eq!(PcraftBundle::open(&source, &Limits::default(), &|| false).err(), Some(Error::Unrecognized));

    let reads = source.read.borrow();
    // The signature of the file is read on its own before.
    let walk = &reads[reads.iter().position(|r| *r == (0..30)).unwrap()..];
    // Only the header of each large entry.
    let headers: Vec<_> = (0..20).map(|k| k * large.len() as u64).map(|at| at..at + 30).collect();
    assert_eq!(walk[..20], headers);
    // The blocks grow again over the empty entries.
    assert_eq!(walk.last().unwrap().end, source.len());
    assert!(walk.len() < 40, "{} reads", walk.len());
}

#[test]
fn a_list_of_entries_over_the_limit_is_not_read() {
    // A ZIP signature and an end record separated by a 65 MiB central directory.
    struct Sparse(Vec<u8>);
    const SIZE: u32 = 65 << 20;
    const START: u32 = 4;
    const END: u64 = (START + SIZE) as u64;
    impl ByteSource for Sparse {
        fn len(&self) -> u64 {
            END + self.0.len() as u64
        }

        fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<()> {
            match (offset, buf.len()) {
                (0, 4) => buf.copy_from_slice(b"PK\x03\x04"),
                (END, len) if len == self.0.len() => buf.copy_from_slice(&self.0),
                _ => panic!("unexpected read at {offset} for {} bytes", buf.len()),
            }
            Ok(())
        }
    }
    let mut end = zip(&[]);
    end[10] = 1;
    end[12..16].copy_from_slice(&SIZE.to_le_bytes());
    end[16..20].copy_from_slice(&START.to_le_bytes());
    let result = PcraftBundle::open(&Sparse(end), &Limits::default(), &|| false).err();
    assert!(matches!(&result, Some(Error::LimitExceeded(why)) if why.contains("central directory")), "{result:?}");
}

#[test]
fn a_large_list_of_entries_is_read_in_parts_that_a_cancel_stops() {
    let name = "n".repeat(60_000);
    let mut entries = vec![store("manifest.json", b"{}")];
    entries.extend((0..20).map(|_| store(&name, b"")));
    let source = Noted::new(zip(&entries));
    // Two reads before the list: the file's first bytes and its end record.
    let cancelled = || source.read.borrow().len() == 4;
    assert_eq!(PcraftBundle::open(&source, &Limits::default(), &cancelled).err(), Some(Error::Cancelled));
}

#[test]
fn a_canceled_bundle_stops() {
    let source = Noted::new(file(&noise(1), &noise(2), b""));
    let stop = Cell::new(false);
    let cancelled = || stop.get();
    let bundle = PcraftBundle::open(&source, &Limits::default(), &cancelled).unwrap();
    stop.set(true);
    assert_eq!(bundle.rendition(RenditionKind::Composite), Err(Error::Cancelled));
    assert_eq!(bundle.document::<serde::de::IgnoredAny>().err(), Some(Error::Cancelled));
    assert_eq!(PcraftBundle::open(&source, &Limits::default(), &cancelled).err(), Some(Error::Cancelled));
}
