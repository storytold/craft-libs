//! Files that are read in ranges: the drawings are those of the same bytes in memory, the parts a
//! drawing does not need are not read, and an error of the source ends the read.

use std::cell::{Cell, RefCell};
use std::io;

use craft_cdr::synth::{self, Member};
use craft_cdr::{
    Error, Limits, ReadAt, ReadError, is_cdr, is_cdr_from, is_cdr_from_within, is_cdr_within, read, read_cmx, read_cmx_from, read_from,
    read_with_blends, read_with_blends_from, read_with_effects, read_with_effects_from, synth_cmx,
};

/// The bytes of a drawing's file that the reader reads at a time.
const BLOCK: usize = 16 << 10;

/// A file that counts what is read of it and fails after `allowed` reads.
struct File {
    bytes: Vec<u8>,
    read: Cell<usize>,
    reads: Cell<usize>,
    allowed: usize,
}

impl File {
    fn new(bytes: Vec<u8>) -> Self {
        Self::failing(bytes, usize::MAX)
    }

    fn failing(bytes: Vec<u8>, allowed: usize) -> Self {
        File { bytes, read: Cell::new(0), reads: Cell::new(0), allowed }
    }
}

impl ReadAt for File {
    fn len(&self) -> u64 {
        self.bytes.len() as u64
    }

    fn read_at(&self, offset: u64, out: &mut [u8]) -> io::Result<()> {
        assert!(self.reads.get() <= self.allowed, "a read after one that failed");
        self.reads.set(self.reads.get() + 1);
        if self.reads.get() > self.allowed {
            return Err(io::Error::other("the disk is gone"));
        }
        let at = usize::try_from(offset).unwrap();
        out.copy_from_slice(&self.bytes[at..at + out.len()]);
        self.read.set(self.read.get() + out.len());
        Ok(())
    }
}

/// What a read in ranges gives, as a read of the bytes in memory gives it.
fn in_file<T>(read: Result<T, ReadError>) -> Result<T, Error> {
    read.map_err(|e| match e {
        ReadError::File(e) => e,
        ReadError::Source(e) => panic!("{e}"),
    })
}

/// What `read` gives for `bytes` as a file that is read in ranges.
pub(crate) fn ranged<T>(bytes: &[u8], limits: Limits, read: fn(&dyn ReadAt, Limits) -> Result<T, ReadError>) -> Result<T, Error> {
    in_file(read(&File::new(bytes.to_vec()), limits))
}

/// Files of each kind: `WL` files, RIFF files and packages, compressed and not.
fn drawings() -> Vec<Vec<u8>> {
    let mut files: Vec<Vec<u8>> = b"elm".map(synth::wl_sample).to_vec();
    for version in [300, 500, 700, 1100, 1300, 1400, 1500, 1600, 2100, 2700] {
        files.extend([false, true].map(|compress| synth::sample_file(version, compress && version >= 700)));
    }
    files.extend([synth::feature_sample(1300, false), synth::feature_sample(1300, true)]);
    files
}

/// RIFF file `file` with a chunk of `len` bytes that no reader uses before the others.
fn padded(file: &[u8], len: usize) -> Vec<u8> {
    let mut out = file[..12].to_vec();
    out.extend(b"JUNK");
    out.extend(u32::try_from(len).unwrap().to_le_bytes());
    out.resize(out.len() + len, 0);
    out.extend(&file[12..]);
    let size = u32::try_from(out.len() - 8).unwrap();
    out[4..8].copy_from_slice(&size.to_le_bytes());
    out
}

/// Every read of a `.cdr` file gives for `bytes` in ranges what it gives for them in memory.
fn check(bytes: &[u8]) {
    let file = File::new(bytes.to_vec());
    let limits = Limits::default();
    assert_eq!(is_cdr_from(&file).unwrap(), is_cdr(bytes));
    assert_eq!(in_file(read_from(&file, limits)), read(bytes, limits));
    assert_eq!(in_file(read_with_blends_from(&file, limits)), read_with_blends(bytes, limits));
    assert_eq!(in_file(read_with_effects_from(&file, limits)), read_with_effects(bytes, limits));
}

#[test]
fn a_drawing_read_in_ranges_is_the_one_read_from_memory() {
    for file in drawings() {
        assert!(is_cdr(&file) && read(&file, Limits::default()).is_ok());
        check(&file);
        // Cut short at each of its parts.
        for cut in (0..file.len()).step_by(file.len() / 40 + 1) {
            check(&file[..cut]);
        }
    }
    let file = synth_cmx::sample();
    let limits = Limits::default();
    for cut in (0..=file.len()).rev() {
        let cut = &file[..cut];
        assert_eq!(in_file(read_cmx_from(&File::new(cut.to_vec()), limits)), read_cmx(cut, limits));
    }
}

/// The records lie across the ranges that the reader reads at a time, at every place.
#[test]
fn records_across_two_blocks_read_as_in_memory() {
    let (drawing, cmx) = (synth::sample(1300, false), synth_cmx::sample());
    let limits = Limits::default();
    let (whole, whole_cmx) = (read(&drawing, limits).unwrap(), read_cmx(&cmx, limits).unwrap());
    // The block ends in the last bytes of the file first, in its header at last.
    for pad in (BLOCK - drawing.len()..BLOCK - 20).step_by(6) {
        assert_eq!(read_from(&File::new(padded(&drawing, pad)), limits).unwrap(), whole, "{pad}");
    }
    for pad in (BLOCK - cmx.len()..BLOCK - 20).step_by(2) {
        assert_eq!(read_cmx_from(&File::new(padded(&cmx, pad)), limits).unwrap(), whole_cmx, "{pad}");
    }
}

#[test]
fn a_compressed_list_stops_reading_at_the_inflate_limit() {
    let mut payload = vec![0; BLOCK];
    let mut seed = 1u32;
    for _ in 0..(BLOCK * 8) {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        payload.push(seed as u8);
    }
    let bytes = synth::riff(1100, &[synth::cmpr(&[synth::chunk(b"junk", payload)])]);
    let limits = Limits { inflated: 1024, ..Limits::default() };
    let file = File::new(bytes);
    assert!(matches!(read_from(&file, limits), Err(ReadError::File(Error::Limit("inflated size")))));
    assert!(file.read.get() < file.bytes.len() / 2, "{} bytes read", file.read.get());

    let failing = File::failing(file.bytes, file.reads.get() - 1);
    assert!(matches!(read_from(&failing, limits), Err(ReadError::Source(e)) if e.to_string() == "the disk is gone"));
}

#[test]
fn a_late_bitmap_does_not_read_earlier_bitmap_bodies() {
    let v = synth::V(1300);
    let unused = 16 * BLOCK;
    let mut early = vec![0; unused];
    early[..4].copy_from_slice(&1u32.to_le_bytes());
    let bitmap = synth::Bitmap { model: 5, bpp: 8, width: 1, height: 1, palette: vec![], rows: vec![vec![128]] };
    let bitmaps = synth::list(b"bmpt", vec![synth::chunk(b"bmp ", early), synth::bmp(v, 2, &bitmap, None)]);
    let object = synth::bitmap_object(v, 2, (0.0, 20.0), (20.0, 0.0), None);
    let page = synth::page(false, vec![synth::layer(v, [0, 0, 0, 0x98], "Art", vec![object])]);
    let file = File::new(synth::riff(1300, &[bitmaps, page]));
    let limits = Limits::default();
    let drawing = read_from(&file, limits).unwrap();
    assert_eq!(drawing, read(&file.bytes, limits).unwrap());
    assert!(matches!(drawing.pages[0].layers[0].objects.as_slice(), [craft_cdr::model::Object::Image(_)]));
    assert!(file.read.get() < unused / 2, "{} bytes read", file.read.get());
}

#[test]
fn a_cmx_arrowhead_table_with_no_named_heads_is_skipped() {
    let limits = Limits::default();
    let mut bytes = synth_cmx::sample();
    let expected = read_cmx(&bytes, limits).unwrap();
    let unused = vec![0; 16 * BLOCK];
    bytes.extend(synth_cmx::chunk(b"rarw", &unused));
    let size = u32::try_from(bytes.len() - 8).unwrap();
    bytes[4..8].copy_from_slice(&size.to_le_bytes());
    let file = File::new(bytes);
    assert_eq!(read_cmx_from(&file, limits).unwrap(), expected);
    assert!(file.read.get() < unused.len() / 2, "{} bytes read", file.read.get());
}

#[test]
fn duplicate_cmx_headers_and_tables_are_skipped() {
    let limits = Limits::default();
    let sample = synth_cmx::sample();
    let expected = read_cmx(&sample, limits).unwrap();
    let unused = vec![0; 16 * BLOCK];
    for id in [b"cont", b"rclr"] {
        let mut bytes = sample.clone();
        bytes.extend(synth_cmx::chunk(id, &unused));
        let size = u32::try_from(bytes.len() - 8).unwrap();
        bytes[4..8].copy_from_slice(&size.to_le_bytes());
        assert_eq!(read_cmx(&bytes, limits).unwrap(), expected);
        let file = File::new(bytes);
        assert_eq!(read_cmx_from(&file, limits).unwrap(), expected);
        assert!(file.read.get() < unused.len() / 2, "{} bytes read for {id:?}", file.read.get());
    }
}

#[test]
fn what_a_drawing_does_not_need_is_not_read() {
    const UNUSED: usize = 4 << 20;
    let limits = Limits::default();
    let picture = Member { name: "previews/thumbnail.png".into(), data: vec![7; UNUSED], deflate: false };
    let body = |version: u16| {
        let mut body = vec![synth::chunk(b"vrsn", version.to_le_bytes().to_vec())];
        body.extend(synth::sample_content(version));
        body
    };
    let packages = [
        synth::zip(&[picture.clone(), Member { name: "content/riffData.cdr".into(), data: synth::sample(1500, true), deflate: true }], b""),
        synth::package16(2100, &body(2100), true, &[picture]),
    ];
    let riffs = [300, 700, 1300].map(|version| padded(&synth::sample(version, version > 300), UNUSED));
    for bytes in riffs.into_iter().chain(packages) {
        let expected = read(&bytes, limits).unwrap();
        let file = File::new(bytes);
        assert!(is_cdr_from(&file).unwrap());
        assert_eq!(read_from(&file, limits).unwrap(), expected);
        assert!(file.read.get() < UNUSED / 8, "{} bytes read", file.read.get());
    }
    let file = File::new(padded(&synth_cmx::sample(), UNUSED));
    assert_eq!(read_cmx_from(&file, limits).unwrap(), read_cmx(&file.bytes, limits).unwrap());
    assert!(file.read.get() < UNUSED / 8, "{} bytes read", file.read.get());
}

/// Stored members take nothing from what may be inflated.
#[test]
fn a_stored_package_is_read_when_nothing_may_be_inflated() {
    let limits = Limits { inflated: 0, ..Limits::default() };
    for version in [1400, 2100] {
        let whole = read(&synth::sample_file(version, false), limits).unwrap();
        assert!(!whole.pages.is_empty());
        assert_eq!(ranged(&synth::sample_file(version, false), limits, read_from).unwrap(), whole);
        assert!(ranged(&synth::sample_file(version, true), limits, read_from).is_err());
    }
}

/// Whichever read fails, its error is the result, and nothing is read after it.
#[test]
fn an_error_of_the_source_ends_the_read() {
    type Reads = fn(&File) -> Result<(), ReadError>;
    let cdr: Reads = |file| read_from(file, Limits::default()).map(drop);
    let cmx: Reads = |file| read_cmx_from(file, Limits::default()).map(drop);
    let found: Reads = |file| is_cdr_from(file).map(drop).map_err(ReadError::Source);
    let mut cases: Vec<(Vec<u8>, Reads)> = drawings().into_iter().flat_map(|file| [(file.clone(), cdr), (file, found)]).collect();
    cases.push((synth_cmx::sample(), cmx));
    for (bytes, read) in cases {
        let file = File::new(bytes.clone());
        read(&file).unwrap();
        let reads = file.reads.get();
        assert!(reads > 0);
        for allowed in 0..reads {
            let error = read(&File::failing(bytes.clone(), allowed)).unwrap_err();
            assert!(matches!(&error, ReadError::Source(e) if e.to_string() == "the disk is gone"), "{allowed} of {reads}: {error:?}");
            assert_eq!(error.to_string(), "the disk is gone");
        }
    }
}

/// A file whose reader may allocate at most `room` bytes at a time, with the most it asked for.
struct Tight {
    bytes: Vec<u8>,
    room: usize,
    asked: Cell<usize>,
}

impl Tight {
    fn new(bytes: &[u8], room: usize) -> Self {
        Tight { bytes: bytes.to_vec(), room, asked: Cell::new(0) }
    }
}

impl ReadAt for Tight {
    fn len(&self) -> u64 {
        self.bytes.len() as u64
    }

    fn read_at(&self, offset: u64, out: &mut [u8]) -> io::Result<()> {
        assert!(self.asked.get() <= self.room, "a read after a refused allocation");
        let at = usize::try_from(offset).unwrap();
        out.copy_from_slice(&self.bytes[at..at + out.len()]);
        Ok(())
    }

    fn check_memory(&self, bytes: usize) -> io::Result<()> {
        assert!(self.asked.get() <= self.room, "an allocation after a refused one");
        self.asked.set(self.asked.get().max(bytes));
        if bytes > self.room { Err(io::ErrorKind::OutOfMemory.into()) } else { Ok(()) }
    }
}

/// The source is asked before the ranges of the file, the inflated bytes and the decoded pictures
/// are allocated, and can end the read there.
#[test]
fn the_source_decides_whether_the_reader_may_allocate() {
    const LONG: usize = 1 << 20;
    const SIDE: u32 = 512;
    // One byte a pixel in the file, three decoded.
    let rows = vec![vec![1; SIDE as usize]; SIDE as usize];
    let bitmap = synth::Bitmap { model: 10, bpp: 8, width: SIDE, height: SIDE, palette: vec![[1, 2, 3], [4, 5, 6]], rows };
    let decoded = (SIDE * SIDE * 3) as usize;
    let picture = |version: u16| {
        let v = synth::V(version);
        let object = synth::bitmap_object(v, 2, (0.0, 20.0), (20.0, 0.0), None);
        let page = synth::page(false, vec![synth::layer(v, [0, 0, 0, 0x98], "Art", vec![object])]);
        vec![synth::chunk(b"vrsn", version.to_le_bytes().to_vec()), synth::list(b"bmpt", vec![synth::bmp(v, 2, &bitmap, None)]), page]
    };
    let mut list = vec![synth::cmpr(&[synth::chunk(b"JUNK", vec![0; LONG])])];
    list.extend(synth::sample_content(1300));
    let cases = [
        ("a compressed list", synth::riff(1300, &list), LONG),
        ("a package's RIFF stream", synth::package14(padded(&synth::sample(1500, false), LONG), true), LONG),
        ("a stored member", synth::package14(padded(&synth::sample(1500, false), LONG), false), LONG),
        ("a picture", synth::riff(1300, &picture(1300)), decoded),
        ("a picture in a package", synth::package14(synth::riff(1500, &picture(1500)), true), decoded),
        ("a picture in a data stream", synth::package16(2100, &picture(2100), true, &[]), decoded),
        ("a file of version 1", [synth::wl_sample(b'l'), vec![0; LONG]].concat(), LONG),
    ];
    for (what, bytes, least) in cases {
        let limits = Limits::default();
        let file = Tight::new(&bytes, usize::MAX);
        let expected = read(&bytes, limits).unwrap();
        assert_eq!(read_from(&file, limits).unwrap(), expected, "{what}");
        let most = file.asked.get();
        assert!(most >= least && most <= 3 * least, "{what}: {most}");
        assert_eq!(read_from(&Tight::new(&bytes, most), limits).unwrap(), expected, "{what}");
        let refused = read_from(&Tight::new(&bytes, most - 1), limits);
        assert!(matches!(&refused, Err(ReadError::Source(e)) if e.kind() == io::ErrorKind::OutOfMemory), "{what}: {refused:?}");
    }
}

struct MemoryCalls<'a> {
    bytes: &'a [u8],
    sizes: RefCell<Vec<usize>>,
    refuse: Option<usize>,
}

const REFUSAL: &str = "the source refused this allocation";

impl ReadAt for MemoryCalls<'_> {
    fn len(&self) -> u64 {
        self.bytes.len() as u64
    }

    fn read_at(&self, offset: u64, out: &mut [u8]) -> io::Result<()> {
        let at = usize::try_from(offset).unwrap();
        out.copy_from_slice(&self.bytes[at..at + out.len()]);
        Ok(())
    }

    fn check_memory(&self, bytes: usize) -> io::Result<()> {
        let mut sizes = self.sizes.borrow_mut();
        sizes.push(bytes);
        if self.refuse == Some(sizes.len()) { Err(io::Error::new(io::ErrorKind::OutOfMemory, REFUSAL)) } else { Ok(()) }
    }
}

#[test]
fn the_source_can_refuse_each_allocation_of_a_pattern_and_a_redirected_compressed_list() {
    let v = synth::V(1300);
    let inks = [synth::color(2, [0, 100, 0, 0]), synth::color(5, [0, 0, 255, 0])];
    let fill = v.tiles(1, synth::Tile { picture: 9, size: [127_000, 63_500], ..synth::Tile::default() }, Some(inks));
    let rows = vec![vec![0xaa, 0xff]; 19];
    let pattern = synth::bmpf(9, 10, &rows);
    let object = synth::object(v, 1, &[(20, 1u32.to_le_bytes().to_vec()), (30, v.rect(72.0, 36.0, 0.0))], None);
    let doc = synth::list(b"doc ", vec![synth::list(b"filt", vec![synth::chunk(b"fild", fill)]), synth::list(b"bmpt", vec![pattern])]);
    let page = synth::page(false, vec![synth::layer(v, [0, 0, 0, 0x98], "Art", vec![object])]);
    let pattern = synth::file_of(v.0, vec![doc, page]);

    let cmpr = synth::cmpr(&synth::sample_content(1700));
    let synth::Node::Chunk(_, body) = &cmpr else { panic!("expected a compressed list") };
    // The first packed length includes the eight bytes of the CPng header.
    let packed = u32::from_le_bytes(body[4..8].try_into().unwrap()) as usize - 8;
    // The prebuilt list is a chunk, so its entire payload goes into the data stream.
    let package = synth::package16_with(1700, &[cmpr], false, &[], &[]);

    // The decoded tile has two bytes per row. Only the on-disk rows are padded.
    for (what, bytes, guarded_size) in [("pattern", pattern, 2 * rows.len()), ("compressed list", package, packed)] {
        let limits = Limits::default();
        let source = MemoryCalls { bytes: &bytes, sizes: RefCell::default(), refuse: None };
        assert_eq!(read_from(&source, limits).unwrap(), read(&bytes, limits).unwrap());
        let sizes = source.sizes.into_inner();
        assert_eq!(sizes.iter().filter(|&&size| size == guarded_size).count(), 1, "{what}: {sizes:?}");
        for call in 1..=sizes.len() {
            let source = MemoryCalls { bytes: &bytes, sizes: RefCell::default(), refuse: Some(call) };
            let result = read_from(&source, limits);
            assert!(
                matches!(&result, Err(ReadError::Source(e)) if e.kind() == io::ErrorKind::OutOfMemory && e.to_string() == REFUSAL),
                "{what}, call {call}: {result:?}"
            );
        }
    }
}

/// `is_cdr` and `is_cdr_from` take the default number of members, and their `_within` forms the caller's.
#[test]
fn a_package_of_many_members_is_a_drawing_within_the_callers_limits() {
    let members = Limits::default().members;
    let mut files = vec![Member { name: "content/riffData.cdr".into(), data: synth::sample(1500, false), deflate: true }];
    files.extend((0..members).map(|i| Member { name: format!("extra/{i}"), data: Vec::new(), deflate: false }));
    let file = File::new(synth::zip(&files, b""));
    let more = Limits { members: members + 1, ..Limits::default() };
    assert!(!is_cdr(&file.bytes) && !is_cdr_from(&file).unwrap());
    assert!(is_cdr_within(&file.bytes, more) && is_cdr_from_within(&file, more).unwrap());
    assert_eq!(read(&file.bytes, Limits::default()), Err(Error::Limit("package member count")));
    assert!(read(&file.bytes, more).is_ok());
}

/// The chunks of a drawing may start past the 4 GiB that a u32 counts, and so may the bytes that its
/// compressed lists inflate to.
#[cfg(target_pointer_width = "64")]
#[test]
fn chunks_past_4_gib_are_read() {
    /// A RIFF file with a chunk of zeros after its header, which no read asks for whole.
    struct Sparse {
        head: Vec<u8>,
        unused: u32,
        tail: Vec<u8>,
    }

    impl ReadAt for Sparse {
        fn len(&self) -> u64 {
            (self.head.len() + self.tail.len()) as u64 + u64::from(self.unused)
        }

        fn read_at(&self, offset: u64, out: &mut [u8]) -> io::Result<()> {
            let tail = self.head.len() as u64 + u64::from(self.unused);
            for (at, byte) in (offset..).zip(out) {
                *byte = match at.checked_sub(tail) {
                    Some(at) => self.tail[at as usize],
                    None => self.head.get(at as usize).copied().unwrap_or(0),
                };
            }
            Ok(())
        }
    }

    let check = |sample: &[u8], size: u32, unused: u32, warnings: &[craft_cdr::Warning]| {
        let head = [&b"RIFF"[..], &size.to_le_bytes(), &sample[8..12], b"JUNK", &unused.to_le_bytes()].concat();
        let file = Sparse { head, unused, tail: sample[12..].to_vec() };
        let d = read_from(&file, Limits { input: usize::MAX, ..Limits::default() }).unwrap();
        let expected = read(sample, Limits::default()).unwrap();
        assert_eq!((d.pages, d.page_size), (expected.pages, expected.page_size));
        assert_eq!(d.warnings, [warnings, &expected.warnings].concat());
    };
    // The file is as long as the size in its header can say, and the inflated bytes come after it.
    let compressed = synth::sample(1300, true);
    let size = u32::MAX - 1;
    check(&compressed, size, size - u32::try_from(compressed.len()).unwrap(), &[]);
    // A longer file has a wrong size in its header, and is read to its end.
    check(&synth::sample(1300, false), 0, u32::MAX - 1, &[craft_cdr::Warning::Damaged]);
}

#[test]
fn a_file_past_the_input_limit_is_not_read() {
    let bytes = synth::sample(1300, false);
    let limits = Limits { input: bytes.len() - 1, ..Limits::default() };
    let file = File::failing(bytes, 0);
    assert!(matches!(read_from(&file, limits), Err(ReadError::File(Error::Limit("input size")))));
    assert!(matches!(read_cmx_from(&file, limits), Err(ReadError::File(Error::Limit("input size")))));
}

#[test]
fn a_source_longer_than_a_slice_is_not_read() {
    struct Oversized;

    impl ReadAt for Oversized {
        fn len(&self) -> u64 {
            isize::MAX as u64 + 1
        }

        fn read_at(&self, _: u64, _: &mut [u8]) -> io::Result<()> {
            panic!("an oversized source was read");
        }
    }

    let limits = Limits { input: usize::MAX, ..Limits::default() };
    assert!(!is_cdr_from(&Oversized).unwrap());
    assert!(matches!(read_from(&Oversized, limits), Err(ReadError::File(Error::Limit("input size")))));
    assert!(matches!(read_cmx_from(&Oversized, limits), Err(ReadError::File(Error::Limit("input size")))));
}
