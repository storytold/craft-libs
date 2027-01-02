//! Files read from a source in parts give what the same bytes in memory give.

use std::io::{self, Cursor, Read, Seek, SeekFrom};

use super::{cat, e32, emf, erec, f32s, h16, h32, plus_comment, plus_header, prec, wmf, wmfc_chunks, wrec};
use crate::parts::WINDOW;
use crate::{CgmError, Kind, PartReader, ends_early, parse, parse_blended, parse_cgm, parse_pict, parse_pict_blended, unit_facts};

/// A source that keeps count of what is read from it, and fails once at `bad` when that is given.
struct Counted {
    file: Cursor<Vec<u8>>,
    largest: usize,
    total: usize,
    bad: Option<u64>,
}

impl Counted {
    fn new(bytes: &[u8]) -> Self {
        Self { file: Cursor::new(bytes.to_vec()), largest: 0, total: 0, bad: None }
    }
}

impl Read for &mut Counted {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        let at = self.file.position();
        if self.bad.is_some_and(|bad| (at..at + out.len() as u64).contains(&bad)) {
            self.bad = None;
            out.fill(0xEE);
            return Err(io::Error::new(io::ErrorKind::PermissionDenied, "stopped"));
        }
        self.largest = self.largest.max(out.len());
        let n = self.file.read(out)?;
        self.total += n;
        Ok(n)
    }
}

impl Seek for &mut Counted {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        self.file.seek(to)
    }
}

fn b16(v: &[i16]) -> Vec<u8> {
    v.iter().flat_map(|v| v.to_be_bytes()).collect()
}

/// The points of the line in the Windows metafiles, whose record is larger than a window.
const POINTS: usize = 20_000;

/// Shapes before and after a comment of several windows and a line that is larger than one.
fn wmf_file() -> Vec<u8> {
    let rect = |at: i32| wrec(0x041B, &cat(vec![h16(at + 10), h16(at + 10), h16(at), h16(at)]));
    let line = wrec(0x0325, &cat(vec![h16(POINTS as i32), vec![1; POINTS * 4]]));
    let mut records = vec![rect(0), wrec(0x0626, &vec![9; WINDOW * 4]), line];
    records.extend((0..6000).map(|i| rect(i % 50)));
    wmf(&records, Some([0, 0, 200, 100]))
}

fn emf_file() -> Vec<u8> {
    let rect = |at: i32| erec(43, &cat(vec![e32(at), e32(at), e32(at + 10), e32(at + 10)]));
    let line = erec(87, &cat(vec![vec![0; 16], e32(POINTS as i32), vec![1; POINTS * 4]]));
    let mut records = vec![rect(0), erec(70, &vec![9; WINDOW * 4]), line];
    records.extend((0..4000).map(|i| rect(i % 50)));
    // R2_NOT, for a shape at the end that inverts what is below it.
    records.extend([erec(20, &h32(6)), rect(0)]);
    emf(&records, [0, 0, 200, 100], [0, 0, 5000, 2500])
}

fn pict_file() -> Vec<u8> {
    let mut b = vec![0xA5; 512];
    b.extend(b16(&[0, 0, 0, 100, 200, 0x0011, 0x02FF, 0x0C00, -1, 0]));
    b.extend([0; 20]);
    let rect = |at: i16| b16(&[0x0031, at, at, at + 10, at + 10]);
    b.extend(rect(0));
    // Comments, which have a length of 16 bits, then a color picture's worth of small opcodes.
    for _ in 0..3 {
        b.extend(b16(&[0x00A1, 0, 30_000]));
        b.extend(vec![9; 30_000]);
    }
    b.extend((0..8000).flat_map(|i| rect(i % 50)));
    b.extend([0x00, 0xFF]);
    b
}

fn cgm_file() -> Vec<u8> {
    let el = |class: u16, id: u16, data: &[u8]| {
        let mut b = ((class << 12) | (id << 5) | data.len() as u16).to_be_bytes().to_vec();
        b.extend(data);
        b
    };
    let rect = |at: i16| el(4, 11, &b16(&[at, at, at + 10, at + 10]));
    let mut b = cat(vec![el(0, 1, &[0, 0]), el(1, 1, &[0, 1]), el(0, 3, &[0, 0]), el(0, 4, &[]), rect(0)]);
    // Application data in partitions of an odd length, each with its pad byte.
    b.extend(((7u16 << 12) | (2 << 5) | 31).to_be_bytes());
    for last in [false, false, false, false, true] {
        b.extend((30_001u16 | if last { 0 } else { 0x8000 }).to_be_bytes());
        b.extend(vec![0; 30_002]);
    }
    b.extend((0..8000).flat_map(|i| rect(i % 50)));
    b.extend(cat(vec![el(0, 5, &[]), el(0, 2, &[])]));
    b
}

/// A file, whole and cut short in the window it starts with, in its large record and near its end.
fn cuts(file: &[u8]) -> impl Iterator<Item = &[u8]> {
    [0, 1, 5, 30, 600, WINDOW - 1, WINDOW + 1, file.len() - 3, file.len()].into_iter().map(|n| &file[..n])
}

#[test]
fn a_windows_metafile_read_in_parts_is_the_one_read_from_memory() {
    for (kind, file) in [(Kind::Wmf, wmf_file()), (Kind::Emf, emf_file())] {
        let whole = parse(&file).unwrap();
        assert!(whole.items.len() > 4000 && !whole.truncated, "{kind:?}");
        let inverts = parse_blended(&file).unwrap().blends.iter().flatten().count();
        assert_eq!(inverts, usize::from(kind == Kind::Emf), "{kind:?}");
        for bytes in cuts(&file) {
            let mut source = Counted::new(bytes);
            let mut reader = PartReader::new(&mut source).unwrap();
            let what = format!("{kind:?}, {} bytes", bytes.len());
            assert_eq!(reader.sniff(), crate::sniff(bytes), "{what}");
            // Each call starts at the file's beginning, so their order is free.
            assert_eq!(reader.ends_early(kind).unwrap(), ends_early(bytes, kind), "{what}");
            assert_eq!(reader.parse().unwrap(), parse(bytes), "{what}");
            assert_eq!(reader.parse_blended().unwrap(), parse_blended(bytes), "{what}");
            assert_eq!(reader.unit_facts().unwrap(), unit_facts(bytes), "{what}");
        }
        // One window for the small records, and the large line on its own. The comment is passed over.
        let mut source = Counted::new(&file);
        PartReader::new(&mut source).unwrap().parse().unwrap().unwrap();
        let line = POINTS * 4;
        assert!((line..line + 64).contains(&source.largest), "{kind:?}: {} bytes at once", source.largest);
        assert!(source.total < file.len(), "{kind:?}: {} of {} bytes read", source.total, file.len());
    }
}

#[test]
fn a_quickdraw_picture_read_in_parts_is_the_one_read_from_memory() {
    let file = pict_file();
    assert_eq!(parse_pict(&file).unwrap().items.len(), 8001);
    for bytes in cuts(&file) {
        let mut source = Counted::new(bytes);
        let mut reader = PartReader::new(&mut source).unwrap();
        assert_eq!(reader.parse_pict().unwrap(), parse_pict(bytes), "{} bytes", bytes.len());
        assert_eq!(reader.parse_pict_blended().unwrap(), parse_pict_blended(bytes), "{} bytes", bytes.len());
        assert_eq!(reader.parse().unwrap(), parse(bytes), "{} bytes", bytes.len());
        assert!(source.largest <= WINDOW, "{} bytes at once", source.largest);
    }
}

/// 1000 images of packed rows, so that some rows and headers lie across two windows, and an inversion.
#[test]
fn the_images_and_blends_of_a_quickdraw_picture_are_read_across_windows() {
    let mut b = vec![0; 512];
    b.extend(b16(&[0, 0, 0, 100, 200, 0x0011, 0x02FF, 0x0C00, -1, 0]));
    b.extend([0; 20]);
    for i in 0..1000 {
        // The bounds, the pixel map's fields, two colors, the source, the target and the mode.
        b.extend(b16(&[0x0098, 0x8008u16 as i16, 0, 0, 2, 8]));
        b.extend(b16(&[0, 0, 0, 0, 72, 0, 72, 0, 0, 8, 1, 8, 0, 0, 0, 0, 0, 0]));
        b.extend(b16(&[0, 0, 0, 1, 0, -1, 0, 0, 1, 0, 0, -1]));
        b.extend(b16(&[0, 0, 2, 8, i % 90, i % 90, i % 90 + 2, i % 90 + 8, 0]));
        b.extend([2, 0xF9, (i % 2) as u8, 9, 7, 1, 0, 1, 0, 1, 0, 1, 0]);
        b.resize(b.len().next_multiple_of(2), 0);
    }
    b.extend(b16(&[0x0033, 0, 0, 10, 10, 0x00FF]));
    let want = parse_pict_blended(&b).unwrap();
    // The inversion draws the white below it, then itself.
    assert_eq!((want.picture.items.len(), want.blends.last()), (1002, Some(&Some(crate::Blend::Difference))));
    assert_eq!(parse_blended(&b).as_ref(), Ok(&want), "a QuickDraw picture among the other formats");
    assert_eq!(PartReader::new(Cursor::new(&b)).unwrap().parse_pict_blended().unwrap(), Ok(want));
    assert_eq!(PartReader::new(Cursor::new(&b)).unwrap().parse_pict().unwrap(), parse_pict(&b));
}

/// The chunks of an EMF are the only drawing of the file, and the second one lies across two windows.
#[test]
fn an_emf_inside_a_windows_metafile_is_read_across_windows() {
    let inside = emf_file();
    let sizes: Vec<usize> = inside.chunks(30_000).map(<[u8]>::len).collect();
    let file = wmf(&wmfc_chunks(&inside, &sizes), None);
    let want = parse(&file);
    assert!(want.as_ref().unwrap().items.len() > 4000);
    assert_eq!(PartReader::new(Cursor::new(&file)).unwrap().parse().unwrap(), want);
}

#[test]
fn a_cgm_read_in_parts_is_the_one_read_from_memory() {
    let file = cgm_file();
    assert_eq!(parse_cgm(&file, 72.0).unwrap().picture.items.len(), 8001);
    for bytes in cuts(&file) {
        let mut source = Counted::new(bytes);
        let mut reader = PartReader::new(&mut source).unwrap();
        assert_eq!(reader.parse_cgm(72.0).unwrap(), parse_cgm(bytes, 72.0), "{} bytes", bytes.len());
        assert!(source.largest <= WINDOW, "{} bytes at once", source.largest);
    }
}

/// A clear text CGM is told from a file of another kind, also after a comment longer than a window.
#[test]
fn a_clear_text_cgm_is_named_after_a_long_comment() {
    let after = |rest: &str| format!(" %{}%\n{rest}", "x".repeat(WINDOW * 2)).into_bytes();
    for (file, want) in [
        (after("beg_mf 'a';"), CgmError::NotBinary),
        (after("%b% BEGMF"), CgmError::NotBinary),
        (after("BEGM"), CgmError::NotCgm),
        (after("%BEGMF"), CgmError::NotCgm),
        (b"0 ".to_vec(), CgmError::NotBinary),
    ] {
        assert_eq!(parse_cgm(&file, 72.0).unwrap_err(), want);
        let mut source = Counted::new(&file);
        assert_eq!(PartReader::new(&mut source).unwrap().parse_cgm(72.0).unwrap().unwrap_err(), want);
    }
}

/// The records of a scan are passed by their headers: what is inside a large one is not read.
#[test]
fn a_record_past_the_end_of_the_file_is_not_read() {
    let mut file = emf(&[erec(43, &cat(vec![e32(0), e32(0), e32(9), e32(9)]))], [0, 0, 20, 10], [0, 0, 500, 250]);
    // The end record claims almost 4 GiB.
    let end = file.len() - 20;
    file[end..end + 4].copy_from_slice(&70u32.to_le_bytes());
    file[end + 4..end + 8].copy_from_slice(&0xFFFF_FFF0u32.to_le_bytes());
    let mut source = Counted::new(&file);
    let mut reader = PartReader::new(&mut source).unwrap();
    assert_eq!(reader.parse().unwrap().unwrap().items.len(), 1);
    assert!(reader.ends_early(Kind::Emf).unwrap());
    assert_eq!(source.largest, file.len());

    let large = emf(&[erec(70, &vec![9; WINDOW * 8])], [0, 0, 20, 10], [0, 0, 500, 250]);
    let mut source = Counted::new(&large);
    assert!(!PartReader::new(&mut source).unwrap().ends_early(Kind::Emf).unwrap());
    assert!(source.total <= WINDOW * 2, "{} of {} bytes read", source.total, large.len());
}

/// A source that fails gives its error and no picture of what came before, also from a reader that
/// takes a file cut short.
#[test]
fn an_error_of_the_source_is_not_the_end_of_the_file() {
    let stopped = |error: io::Error| (error.kind(), error.to_string());
    let want = (io::ErrorKind::PermissionDenied, "stopped".to_string());
    let failing = |file: Vec<u8>| Counted { bad: Some(file.len() as u64 - 40), ..Counted::new(&file) };

    let mut source = failing(emf_file());
    let mut reader = PartReader::new(&mut source).unwrap();
    assert_eq!(stopped(reader.parse().unwrap_err()), want);
    // Nothing of the failed read is left for the next one.
    assert_eq!(reader.parse().unwrap(), parse(&emf_file()));
    let mut source = failing(wmf_file());
    let mut reader = PartReader::new(&mut source).unwrap();
    assert_eq!(stopped(reader.parse().unwrap_err()), want);
    let mut source = failing(pict_file());
    assert_eq!(stopped(PartReader::new(&mut source).unwrap().parse_pict().unwrap_err()), want);
    let mut source = failing(cgm_file());
    assert_eq!(stopped(PartReader::new(&mut source).unwrap().parse_cgm(72.0).unwrap_err()), want);

    // The scans answer from what they can read, so their answer is not given either.
    for (kind, file) in [(Kind::Emf, emf_file()), (Kind::Wmf, wmf_file())] {
        let mut source = failing(file);
        assert_eq!(stopped(PartReader::new(&mut source).unwrap().ends_early(kind).unwrap_err()), want);
    }
    let mut source = Counted { bad: Some(0), ..Counted::new(&emf_file()) };
    assert_eq!(PartReader::new(&mut source).err().map(stopped), Some(want));
}

/// A source that says it is longer than it is.
struct Short(Cursor<Vec<u8>>);

impl Read for Short {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        self.0.read(out)
    }
}

impl Seek for Short {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        let at = self.0.seek(to)?;
        Ok(if matches!(to, SeekFrom::End(_)) { at + 100 } else { at })
    }
}

#[test]
fn a_source_that_ends_before_its_length_is_an_error() {
    let mut reader = PartReader::new(Short(Cursor::new(emf_file()))).unwrap();
    assert_eq!(reader.parse().unwrap_err().kind(), io::ErrorKind::UnexpectedEof);
}

/// The end of each file is passed over, up to the length the source states.
#[test]
fn a_source_that_ends_inside_a_part_passed_over_is_an_error() {
    let missing = |file: &[u8]| PartReader::new(Short(Cursor::new(file[..file.len() - 100].to_vec()))).unwrap();
    let whole = |file: &[u8]| PartReader::new(Cursor::new(file.to_vec())).unwrap();
    fn kind<T>(read: io::Result<T>) -> Option<io::ErrorKind> {
        read.err().map(|error| error.kind())
    }
    let short = Some(io::ErrorKind::UnexpectedEof);

    // Without their end records of 20 and 6 bytes.
    let mut enhanced = emf(&[erec(70, &vec![9; WINDOW * 2])], [0, 0, 200, 100], [0, 0, 5000, 2500]);
    enhanced.truncate(enhanced.len() - 20);
    let mut windows = wmf(&[wrec(0x0626, &vec![9; WINDOW * 2])], None);
    windows.truncate(windows.len() - 6);
    for (format, file) in [(Kind::Emf, enhanced), (Kind::Wmf, windows)] {
        let mut reader = missing(&file);
        assert_eq!(kind(reader.parse()), short, "{format:?}");
        assert_eq!(kind(reader.ends_early(format)), short, "{format:?}");
        assert_eq!(kind(reader.unit_facts()), short, "{format:?}");
        let mut reader = whole(&file);
        assert_eq!(reader.parse().unwrap(), parse(&file), "{format:?}");
        assert!(reader.ends_early(format).unwrap(), "{format:?}");
        assert_eq!(reader.unit_facts().unwrap(), unit_facts(&file), "{format:?}");
    }

    // Up to the end of the third comment, before the rectangles and the end opcode.
    let mut pict = pict_file();
    pict.truncate(pict.len() - 80_002);
    let mut reader = missing(&pict);
    assert_eq!(kind(reader.parse_pict()), short);
    assert_eq!(kind(reader.parse_pict_blended()), short);
    assert_eq!(kind(reader.parse()), short);
    assert_eq!(whole(&pict).parse_pict().unwrap(), parse_pict(&pict));

    // A CGM's elements are all read, but not what comes after its end.
    let mut cgm = cgm_file();
    cgm.resize(cgm.len() + WINDOW * 2, 0);
    assert_eq!(kind(missing(&cgm).parse_cgm(72.0)), short);
    assert_eq!(whole(&cgm).parse_cgm(72.0).unwrap(), parse_cgm(&cgm, 72.0));
}

/// `records` after rectangles that fill all but `left` bytes of the first window.
fn emf_past_a_window(left: usize, records: &[Vec<u8>]) -> Vec<u8> {
    let filler = erec(70, &vec![0; WINDOW - 108 - 8 - left]);
    emf(&[&[filler], records].concat(), [0, 0, 200, 100], [0, 0, 5000, 2500])
}

#[test]
fn an_emf_plus_comment_is_read_across_two_windows() {
    let rect = erec(43, &cat(vec![e32(0), e32(0), e32(9), e32(9)]));
    let fill = prec(0x400A, 0x8000, &cat(vec![h32(0xFFFF_0000), h32(1), f32s(&[0.0, 0.0, 5.0, 5.0])]));
    let plus = plus_comment(&[plus_header(true), fill]);
    for left in [0, 4, 12, 40, 200] {
        let file = emf_past_a_window(left, &[plus.clone(), rect.clone()]);
        let want = parse(&file);
        assert_eq!(want.as_ref().unwrap().items.len(), 1, "the plain rectangle stands in for the filled one");
        assert_eq!(PartReader::new(Cursor::new(&file)).unwrap().parse().unwrap(), want, "{left} bytes before the window's end");
    }
    // The bytes after a comment of 12 bytes are not its identifier.
    let next = erec(crate::emfplus::EMF_PLUS as i32 as u32, &[]);
    let file = emf_past_a_window(12, &[erec(70, &[0; 4]), next, rect]);
    let want = parse(&file);
    assert_eq!(want.as_ref().unwrap().items.len(), 1);
    assert_eq!(PartReader::new(Cursor::new(&file)).unwrap().parse().unwrap(), want);
}

#[test]
fn a_plain_windows_metafile_gives_its_units_from_past_the_first_window() {
    let rect = wrec(0x041B, &cat(vec![h16(500), h16(900), h16(0), h16(0)]));
    let filler = wrec(0x0626, &vec![9; WINDOW * 2]);
    // An escape without its number, then the map mode.
    let file = wmf(&[filler, wrec(0x0626, &[]), wrec(0x0103, &h16(2)), rect], None);
    let mut source = Counted::new(&file);
    let mut reader = PartReader::new(&mut source).unwrap();
    assert_eq!(reader.unit_facts().unwrap(), unit_facts(&file));
    assert_eq!(reader.parse().unwrap(), parse(&file));
    let mut source = Counted { bad: Some(file.len() as u64 - 20), ..Counted::new(&file) };
    assert_eq!(PartReader::new(&mut source).unwrap().unit_facts().unwrap_err().kind(), io::ErrorKind::PermissionDenied);
}
