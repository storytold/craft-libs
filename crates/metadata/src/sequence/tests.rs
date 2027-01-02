use super::*;
use crate::focus::{HEADER_PREFIX, read_header};
use craft_tiff::{ByteOrder, IfdBuilder, TiffWriter, Value, tags as t};

/// An Exif TIFF whose maker note holds the drive mode and frame number (both int16u, stored in their
/// entries as the a7 V stores them), after the `SONY DSC ` header as in a HIF or JPEG, or header-less
/// as in an ARW. `None` leaves a tag out.
fn file(make: &str, header: bool, order: ByteOrder, release: Option<u16>, frame: Option<u16>) -> Vec<u8> {
    let mut note = if header { b"SONY DSC \0\0\0".to_vec() } else { Vec::new() };
    let entries: Vec<(u16, u16)> = [(RELEASE_MODE, release), (SEQUENCE_NUMBER, frame)].into_iter().filter_map(|(t, v)| Some((t, v?))).collect();
    order.put_u16(&mut note, entries.len() as u16);
    for (tag, v) in entries {
        order.put_u16(&mut note, tag);
        order.put_u16(&mut note, 3);
        order.put_u32(&mut note, 1);
        order.put_u16(&mut note, v);
        order.put_u16(&mut note, 0);
    }
    order.put_u32(&mut note, 0);
    let mut exif = IfdBuilder::new();
    exif.set(t::MAKER_NOTE, Value::Undefined(note));
    let mut ifd0 = IfdBuilder::new();
    ifd0.set(t::MAKE, Value::Ascii(make.into()));
    ifd0.set(t::MODEL, Value::Ascii("ILCE-7M5".into()));
    ifd0.set_child(t::EXIF_IFD, exif);
    TiffWriter { order, bigtiff: false }.write(&[ifd0]).unwrap()
}

fn header_read(file: &[u8]) -> crate::focus::HeaderRead {
    read_header(file.len() as u64, &mut |off, buf: &mut [u8]| {
        let s = off as usize;
        buf.copy_from_slice(&file[s..s + buf.len()]);
        Ok(())
    })
    .unwrap()
}

#[test]
fn frame_numbers_are_read_with_and_without_the_maker_note_header() {
    for header in [true, false] {
        for order in [ByteOrder::Little, ByteOrder::Big] {
            let third = crate::read_exif(&file("SONY", header, order, Some(2), Some(3))).capture_sequence;
            assert_eq!(third, Some(CaptureSequence { drive: Drive::Continuous, frame: 3, pre_capture: None }), "header {header}, {order:?}");
            let next = crate::read_exif(&file("SONY", header, order, Some(2), Some(4))).capture_sequence;
            assert!(next.and_then(|n| n.press_frame()) > third.and_then(|t| t.press_frame()));
            let single = crate::read_exif(&file("SONY", header, order, Some(0), Some(0))).capture_sequence;
            assert_eq!(single.map(|s| s.drive), Some(Drive::Single));
            assert_eq!(single.and_then(|s| s.press_frame()), None, "a single shot is no press frame");
        }
    }
}

#[test]
fn other_makers_and_incomplete_tags_give_no_sequence() {
    assert!(crate::read_exif(&file("SONY", true, ByteOrder::Little, Some(2), Some(1))).capture_sequence.is_some());
    assert_eq!(crate::read_exif(&file("Canon", true, ByteOrder::Little, Some(2), Some(1))).capture_sequence, None);
    assert_eq!(crate::read_exif(&file("SONY", true, ByteOrder::Little, Some(2), None)).capture_sequence, None);
    assert_eq!(crate::read_exif(&file("SONY", true, ByteOrder::Little, None, Some(1))).capture_sequence, None);
    // a drive mode whose meaning hasn't been checked is kept, but is no press frame
    let other = crate::read_exif(&file("SONY", false, ByteOrder::Little, Some(5), Some(1))).capture_sequence;
    assert_eq!(other.map(|s| s.drive), Some(Drive::Other(5)));
    assert_eq!(other.and_then(|s| s.press_frame()), None);
}

/// The header-only read finds the sequence a whole-file read finds, in a raw, a JPEG and a HEIF,
/// without reading the picture data.
#[test]
fn a_header_read_finds_the_sequence_of_a_whole_read() {
    // a raw: the metadata, then 4 MB of "samples"
    let mut raw = file("SONY", false, ByteOrder::Little, Some(2), Some(7));
    raw.extend((0..4_000_000u32).map(|i| (i * 31 % 251) as u8));
    let whole = crate::extract(&raw).capture_sequence;
    assert!(whole.is_some());
    let r = header_read(&raw);
    assert_eq!(r.sequence, whole);
    assert!(r.bytes_read <= HEADER_PREFIX);
    // a JPEG: the Exif segment, then the scan
    let exif = file("SONY", true, ByteOrder::Little, Some(2), Some(12));
    let mut jpeg = vec![0xff, 0xd8, 0xff, 0xe1];
    jpeg.extend_from_slice(&((exif.len() + 8) as u16).to_be_bytes());
    jpeg.extend_from_slice(b"Exif\0\0");
    jpeg.extend_from_slice(&exif);
    jpeg.extend_from_slice(&[0xff, 0xda, 0, 2]);
    jpeg.extend(std::iter::repeat_n(0x55u8, 3_000_000));
    let whole = crate::extract(&jpeg).capture_sequence;
    assert!(whole.is_some());
    assert_eq!(header_read(&jpeg).sequence, whole);
    // a HEIF whose Exif item lies past the first read, behind the coded picture
    let exif = file("SONY", true, ByteOrder::Little, Some(2), Some(1));
    let noise = |x: u32, y: u32| {
        let h = (x.wrapping_mul(2_654_435_761) ^ y.wrapping_mul(40_503)).wrapping_mul(2_246_822_519) >> 24;
        [h as u16, (h >> 1) as u16, (h >> 2) as u16]
    };
    let spec = craft_heif::testdata::Spec { exif: Some(exif.clone()), ..craft_heif::testdata::Spec::new(512, 512, &noise) };
    let heif = craft_heif::testdata::build(&spec);
    assert!(craft_heif::items::exif_ranges(&heif).unwrap().iter().all(|&(a, _)| a > HEADER_PREFIX));
    let whole = crate::read_exif(&exif).capture_sequence;
    assert!(whole.is_some());
    let r = header_read(&heif);
    assert_eq!(r.sequence, whole);
    assert!(r.bytes_read < heif.len() as u64 / 2);
}

/// Opt-in: compare the header read over real files with a list of their values made by an independent
/// survey (`name <TAB> datetime <TAB> subsec <TAB> 0xb049=<n> <TAB> 0xb04a=<n>` per line).
/// `CRAFT_SEQUENCE_DIR=<photo folder>` and `CRAFT_SEQUENCE_TSV=<the list>`; skipped without them.
#[test]
fn real_files_match_an_independent_survey() {
    let (Ok(dir), Ok(tsv)) = (std::env::var("CRAFT_SEQUENCE_DIR"), std::env::var("CRAFT_SEQUENCE_TSV")) else { return };
    let list = std::fs::read_to_string(&tsv).unwrap();
    let (mut checked, mut mismatched) = (0, Vec::new());
    for line in list.lines().filter(|l| !l.trim().is_empty()) {
        let cols: Vec<&str> = line.split('\t').collect();
        let value = |prefix: &str| cols.iter().find_map(|c| c.strip_prefix(prefix)).and_then(|v| v.parse::<u16>().ok());
        let (release, frame) = (value("0xb049="), value("0xb04a="));
        let path = std::path::Path::new(&dir).join(cols[0]);
        let mut f = std::fs::File::open(&path).unwrap();
        let len = f.metadata().unwrap().len();
        let got = read_header(len, &mut |off, buf| {
            use std::io::{Read, Seek, SeekFrom};
            f.seek(SeekFrom::Start(off))?;
            f.read_exact(buf)
        })
        .unwrap()
        .sequence;
        let want = release.zip(frame).map(|(r, n)| {
            let drive = match r {
                0 => Drive::Single,
                2 => Drive::Continuous,
                v => Drive::Other(v),
            };
            CaptureSequence { drive, frame: u32::from(n), pre_capture: None }
        });
        // (the survey lists drive mode and frame only; pre-capture has its own test)
        if got.map(|g| (g.drive, g.frame)) != want.map(|w| (w.drive, w.frame)) {
            mismatched.push(format!("{}: {got:?} vs {want:?}", cols[0]));
        }
        checked += 1;
    }
    eprintln!("checked {checked} files, {} mismatched", mismatched.len());
    assert!(checked > 0 && mismatched.is_empty(), "{mismatched:#?}");
}

/// An a7 V's ARW-style note with drive mode, frame number and a `0x9400` block of `len` bytes whose
/// pre-capture byte holds `marker` (as stored: 0 and 255 encipher to themselves), for `model`.
fn pre_capture_file(model: &str, len: usize, marker: u8) -> Vec<u8> {
    let order = ByteOrder::Little;
    let mut block = vec![0u8; len];
    if let Some(b) = block.get_mut(0x0182) {
        *b = marker;
    }
    // the IFD: three entries, then the block after it (offsets are into the whole file, filled below)
    let mut note = Vec::new();
    order.put_u16(&mut note, 3);
    for (tag, v) in [(RELEASE_MODE, 2u16), (SEQUENCE_NUMBER, 4)] {
        order.put_u16(&mut note, tag);
        order.put_u16(&mut note, 3);
        order.put_u32(&mut note, 1);
        order.put_u16(&mut note, v);
        order.put_u16(&mut note, 0);
    }
    order.put_u16(&mut note, TAG_9400);
    order.put_u16(&mut note, 7);
    order.put_u32(&mut note, len as u32);
    let value_at = note.len();
    order.put_u32(&mut note, 0);
    order.put_u32(&mut note, 0);
    let block_at = note.len();
    note.extend_from_slice(&block);
    // a header-less note's offsets count from the TIFF start: write once to learn where the note lands
    let build = |note: &[u8]| {
        let mut exif = IfdBuilder::new();
        exif.set(t::MAKER_NOTE, Value::Undefined(note.to_vec()));
        let mut ifd0 = IfdBuilder::new();
        ifd0.set(t::MAKE, Value::Ascii("SONY".into()));
        ifd0.set(t::MODEL, Value::Ascii(model.into()));
        ifd0.set_child(t::EXIF_IFD, exif);
        TiffWriter { order, bigtiff: false }.write(&[ifd0]).unwrap()
    };
    let first = build(&note);
    let note_at = first.windows(note.len()).position(|w| w == note.as_slice()).unwrap();
    note[value_at..value_at + 4].copy_from_slice(&((note_at + block_at) as u32).to_le_bytes());
    build(&note)
}

#[test]
fn an_a7v_frame_says_whether_it_was_pre_captured() {
    let read = |model: &str, len: usize, marker: u8| crate::read_exif(&pre_capture_file(model, len, marker)).capture_sequence;
    let pre = read("ILCE-7M5", 436, 255).unwrap();
    assert_eq!((pre.drive, pre.frame, pre.pre_capture), (Drive::Continuous, 4, Some(true)));
    assert_eq!(read("ILCE-7M5", 436, 0).unwrap().pre_capture, Some(false), "a frame from the full press on");
    // another body, another block layout or an unexpected value: not known, so not said
    assert_eq!(read("ILCE-1", 436, 255).unwrap().pre_capture, None);
    assert_eq!(read("ILCE-7M5", 400, 255).unwrap().pre_capture, None);
    assert_eq!(read("ILCE-7M5", 436, 7).unwrap().pre_capture, None);
}

/// [`pre_capture_file`] for an a7 V, with the `0x9400` block kept apart from the maker note: at the end of
/// the file, past the first read.
fn far_block_file(len: usize, marker: u8) -> Vec<u8> {
    let order = ByteOrder::Little;
    let mut note = Vec::new();
    order.put_u16(&mut note, 3);
    for (tag, v) in [(RELEASE_MODE, 2u16), (SEQUENCE_NUMBER, 4)] {
        order.put_u16(&mut note, tag);
        order.put_u16(&mut note, 3);
        order.put_u32(&mut note, 1);
        order.put_u16(&mut note, v);
        order.put_u16(&mut note, 0);
    }
    order.put_u16(&mut note, TAG_9400);
    order.put_u16(&mut note, 7);
    order.put_u32(&mut note, len as u32);
    // (the file up to the block has one length whatever the offset written here says)
    let build = |block_at: u32| {
        let mut note = note.clone();
        order.put_u32(&mut note, block_at);
        order.put_u32(&mut note, 0);
        let mut exif = IfdBuilder::new();
        exif.set(t::MAKER_NOTE, Value::Undefined(note));
        let mut ifd0 = IfdBuilder::new();
        ifd0.set(t::MAKE, Value::Ascii("SONY".into()));
        ifd0.set(t::MODEL, Value::Ascii("ILCE-7M5".into()));
        ifd0.set_child(t::EXIF_IFD, exif);
        let mut file = TiffWriter { order, bigtiff: false }.write(&[ifd0]).unwrap();
        file.resize(file.len() + 2 * HEADER_PREFIX as usize, 0);
        file
    };
    let mut file = build(build(0).len() as u32);
    let mut block = vec![0u8; len];
    if let Some(b) = block.get_mut(0x0182) {
        *b = marker;
    }
    file.extend_from_slice(&block);
    file
}

/// A `0x9400` block of a length the decoder doesn't read is not fetched, however long the file says it
/// is: the header read still gives the frame number a whole-file read gives. At the a7 V's length it is
/// fetched from wherever it lies.
#[test]
fn a_block_the_decoder_does_not_read_costs_the_header_read_nothing() {
    for len in [3 << 20, 400] {
        let f = far_block_file(len, 255);
        let whole = crate::read_exif(&f).capture_sequence;
        assert_eq!(whole.map(|s| (s.press_frame(), s.pre_capture)), Some((Some(4), None)), "{len}");
        let r = header_read(&f);
        assert_eq!(r.sequence, whole, "{len}");
        assert!(r.bytes_read <= HEADER_PREFIX, "{len}: read {} bytes", r.bytes_read);
    }
    let f = far_block_file(436, 255);
    let whole = crate::read_exif(&f).capture_sequence;
    assert_eq!(whole.and_then(|s| s.pre_capture), Some(true));
    assert_eq!(header_read(&f).sequence, whole);
}
