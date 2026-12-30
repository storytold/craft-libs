//! Malformed maker raw files must decode to an error, never panic: every truncation and random mutations of one
//! small synthetic file per maker layout.

use craft_tiff::tags as t;
use craft_tiff::{ByteOrder, IfdBuilder, ImageData, TiffWriter, Value};
use proptest::prelude::*;

const W: u32 = 32;
const H: u32 = 8;

/// A CFA TIFF the way most makers lay it out: IFD0 (make) + a SubIFD holding the raw strip.
fn cfa_tiff(make: &str, compression: u16, bits: u16, order: ByteOrder) -> Vec<u8> {
    let px = (W * H) as usize;
    // Sony's ARW2 (32767) packs a sample per byte
    let len = if compression == 32767 { px } else { px * 2 };
    let strip: Vec<u8> = (0..len).map(|i| (i * 37 % 251) as u8).collect();
    cfa_strip(make, compression, bits, order, strip, None)
}

fn cfa_strip(make: &str, compression: u16, bits: u16, order: ByteOrder, strip: Vec<u8>, directory: Option<u32>) -> Vec<u8> {
    let mut raw = IfdBuilder::new();
    if let Some(start) = directory {
        raw.set(0xa010, Value::Long(vec![start]));
        raw.set(0xa011, Value::Long(vec![4 * H]));
    }
    raw.set(t::NEW_SUBFILE_TYPE, Value::Long(vec![0]));
    raw.set(t::IMAGE_WIDTH, Value::Long(vec![W]));
    raw.set(t::IMAGE_LENGTH, Value::Long(vec![H]));
    raw.set(t::BITS_PER_SAMPLE, Value::Short(vec![bits]));
    raw.set(t::COMPRESSION, Value::Short(vec![compression]));
    raw.set(t::PHOTOMETRIC, Value::Short(vec![t::photometric::CFA]));
    raw.set(t::CFA_REPEAT_PATTERN_DIM, Value::Short(vec![2, 2]));
    raw.set(t::CFA_PATTERN_EP, Value::Byte(vec![0, 1, 1, 2]));
    raw.set_image(ImageData::Strips { rows_per_strip: H, strips: vec![strip] });
    let mut ifd0 = IfdBuilder::new();
    ifd0.set(t::MAKE, Value::Ascii(make.into()));
    ifd0.set(t::MODEL, Value::Ascii("TEST".into()));
    ifd0.add_sub_ifd(raw);
    TiffWriter::new(order, false).write(&[ifd0]).unwrap()
}

// Constant 32x8 mosaics. Two blocks per row, with zero residuals.
fn compressed_srw(compression: u16) -> Vec<u8> {
    let build = |data, start| cfa_strip("SAMSUNG", compression, 12, ByteOrder::Little, data, start);
    match compression {
        32770 => {
            let mut strip = vec![0, 0x6c, b'1', b'V', 0x46, 8, 0, 32, 0, 0, 64, 0, 128, 0, 2, 0];
            strip.extend([0, 0, 0x80, 0x7f, 0, 0, 0, 0].repeat(H as usize));
            v1_file(strip, (0..H).map(|y| 16 + 8 * y))
        }
        32772 => build([0xd3, 0x4d, 0x34].repeat((W * H / 4) as usize), None),
        32773 => {
            let mut strip = vec![0x45, 0x6b, b'3', b'V', 8, 0, 32, 0, 0, 0, 0, 0, 128, 0, 2, 1];
            let mut row = [0; 16];
            row[3] = 0x3c;
            strip.extend(row.repeat(H as usize));
            build(strip, None)
        }
        _ => unreachable!(),
    }
}

#[cfg(feature = "srw")]
#[test]
fn compressed_srw_seeds_decode_and_obey_limits() {
    let mut limits = craft_raw::Limits::default();
    limits.max_samples = (W * H - 1) as usize;
    for code in [32770, 32772, 32773] {
        let file = compressed_srw(code);
        let raw = craft_raw::decode(&file).unwrap();
        assert_eq!(raw.cfa, craft_raw::probe_info(&file).unwrap().cfa);
        if code == 32772 {
            assert_eq!(raw.cfa.unwrap().name(), "RGGB");
        }
        assert!(matches!(craft_raw::decode_with(&file, &limits), Err(craft_raw::RawError::OverSamples { .. })));
    }
}

fn v1_file(strip: Vec<u8>, offsets: impl Iterator<Item = u32>) -> Vec<u8> {
    let build = |start| cfa_strip("SAMSUNG", 32770, 12, ByteOrder::Little, strip.clone(), Some(start));
    let mut file = build(build(0).len() as u32);
    file.extend(offsets.flat_map(u32::to_le_bytes));
    file
}

#[cfg(feature = "srw")]
#[test]
fn srw_v1_damaged_signature_is_not_a_packed_image() {
    // Six 48-byte rows and two 40-byte rows plus header give exactly
    // the packed size. Set all four widths then keep them for block two.
    let mut strip = vec![0, 0x6c, b'1', b'V', 0x46, 8, 0, 32, 0, 0, 64, 0, 128, 0, 2, 0];
    let mut offsets = Vec::new();
    for y in 0..H {
        let (width, len) = if y < 6 { (10u32, 48) } else { (8, 40) };
        offsets.push(strip.len() as u32);
        let mut row = vec![0; len];
        row[..4].copy_from_slice(&(0x7f800000 | ((width * 0x1111) << 7)).to_le_bytes());
        strip.extend(row);
    }
    assert_eq!(strip.len(), (W * H * 3 / 2) as usize);
    let good = v1_file(strip.clone(), offsets.iter().copied());
    assert_eq!(craft_raw::decode(&good).unwrap().data, craft_raw::RawData::U16(vec![128; (W * H) as usize]));
    strip[3] = b'X';
    let file = v1_file(strip, offsets.into_iter());
    assert!(craft_raw::decode(&file).is_err());
    assert!(craft_raw::probe_info(&file).is_err());
}

#[cfg(feature = "srw")]
#[test]
fn srw_huffman_rejects_impossible_strip_length() {
    let mut strip = [0xd3, 0x4d, 0x34].repeat((W * H / 4) as usize);
    strip.resize((W * H * 22 / 8 + 1) as usize, 0);
    let file = cfa_strip("SAMSUNG", 32772, 12, ByteOrder::Little, strip, None);
    assert!(craft_raw::probe_info(&file).is_err());
    assert!(craft_raw::decode(&file).is_err());
}

#[cfg(feature = "srw")]
#[test]
fn srw_v1_probe_rejects_empty_rows() {
    let mut file = compressed_srw(32770);
    let second = file.len() - 4 * H as usize + 4;
    file[second..second + 4].copy_from_slice(&16u32.to_le_bytes());
    assert!(craft_raw::probe_info(&file).is_err());
    assert!(craft_raw::decode(&file).is_err());
}

/// A Pentax PEF: the raw image in IFD0, wide enough for the dark-border trim.
fn pef(compression: u16) -> Vec<u8> {
    let (w, h) = (264u32, 4u32);
    let mut ifd = IfdBuilder::new();
    ifd.set(t::MAKE, Value::Ascii("PENTAX".into()));
    ifd.set(t::IMAGE_WIDTH, Value::Long(vec![w]));
    ifd.set(t::IMAGE_LENGTH, Value::Long(vec![h]));
    ifd.set(t::BITS_PER_SAMPLE, Value::Short(vec![16]));
    ifd.set(t::COMPRESSION, Value::Short(vec![compression]));
    ifd.set(t::PHOTOMETRIC, Value::Short(vec![t::photometric::CFA]));
    let strip: Vec<u8> = (0..(w * h * 2) as usize).map(|i| if i % 528 < 8 { 0 } else { (i * 7 % 200) as u8 }).collect();
    ifd.set_image(ImageData::Strips { rows_per_strip: h, strips: vec![strip] });
    TiffWriter::new(ByteOrder::Big, false).write(&[ifd]).unwrap()
}

/// A Canon CR2: three placeholder IFDs and IFD3 with a 2-component lossless JPEG frame.
fn cr2() -> Vec<u8> {
    let img: Vec<u16> = (0..(W * H) as usize).map(|i| 1024 + (i * 7919 % 12000) as u16).collect();
    let enc = craft_raw::ljpeg::encode(&img, W as usize / 2, H as usize, 2, 14, 1, 0);
    let mut ifd0 = IfdBuilder::new();
    ifd0.set(t::MAKE, Value::Ascii("Canon".into()));
    let mut ifd3 = IfdBuilder::new();
    ifd3.set(t::COMPRESSION, Value::Short(vec![6]));
    ifd3.set(0xc640, Value::Short(vec![1, 16, 16]));
    ifd3.set_image(ImageData::Strips { rows_per_strip: H, strips: vec![enc] });
    let blank = || IfdBuilder::new().with(1, Value::Short(vec![0]));
    TiffWriter::new(ByteOrder::Little, false).write(&[ifd0, blank(), blank(), ifd3]).unwrap()
}

/// A Panasonic RW2: sensor size, bit depth and raw format in IFD0, 12-bit packed blocks.
fn rw2() -> Vec<u8> {
    let mut ifd = IfdBuilder::new();
    ifd.set(0x0002, Value::Short(vec![W as u16]));
    ifd.set(0x0003, Value::Short(vec![H as u16]));
    ifd.set(0x0004, Value::Short(vec![1]));
    ifd.set(0x0005, Value::Short(vec![2]));
    ifd.set(0x0006, Value::Short(vec![H as u16 - 1]));
    ifd.set(0x0007, Value::Short(vec![W as u16 - 2]));
    ifd.set(0x000a, Value::Short(vec![12]));
    ifd.set(0x002d, Value::Short(vec![5]));
    ifd.set(0x001c, Value::Short(vec![64]));
    ifd.set(0x001d, Value::Short(vec![64]));
    ifd.set(0x001e, Value::Short(vec![64]));
    ifd.set(t::MAKE, Value::Ascii("Panasonic".into()));
    let need = (W * H).div_ceil(10) as usize * 16;
    ifd.set_image(ImageData::Strips { rows_per_strip: H, strips: vec![(0..need).map(|i| (i * 29) as u8).collect()] });
    let mut b = TiffWriter::new(ByteOrder::Little, false).write(&[ifd]).unwrap();
    b[..4].copy_from_slice(b"IIU\0");
    b
}

/// A Panasonic RW2 of raw format `format` (or, with `format` 0, the oldest 16-bit-word kind): sensor size, borders,
/// bit depth, black levels, an in-camera crop and `n` bytes of payload at the end, at `RawDataOffset`. Format 8 also
/// gets two strips covering the payload and a code table.
fn rw2_of(format: u16, bits: u16, n: usize) -> Vec<u8> {
    let u16s = |v: &[u16]| Value::Undefined(v.iter().flat_map(|x| x.to_le_bytes()).collect());
    let build = |off: u32| {
        let mut ifd = IfdBuilder::new();
        for (tag, v) in [(2, W as u16), (3, H as u16), (4, 2), (5, 4), (6, H as u16), (7, W as u16), (9, 2), (0x0a, bits), (0x1c, 128), (0x1d, 128)] {
            ifd.set(tag, Value::Short(vec![v]));
        }
        for (tag, v) in [(0x2f, 2u16), (0x30, 6), (0x31, H as u16 - 2), (0x32, W as u16 - 2)] {
            ifd.set(tag, Value::Short(vec![v]));
        }
        if format == 0 {
            ifd.set(0x000b, Value::Short(vec![34828]));
            ifd.set(t::STRIP_OFFSETS, Value::Long(vec![off]));
        } else {
            ifd.set(0x002d, Value::Short(vec![format]));
            ifd.set(0x0118, Value::Long(vec![off]));
        }
        if format == 8 {
            let table = [
                (6, 62),
                (7, 126),
                (6, 61),
                (5, 28),
                (4, 12),
                (3, 4),
                (3, 2),
                (2, 0),
                (3, 3),
                (3, 5),
                (4, 13),
                (5, 29),
                (6, 60),
                (8, 254),
                (8, 255),
                (12, 4094),
                (12, 4095),
            ];
            ifd.set(0x0040, u16s(&std::iter::once(17).chain(table.iter().flat_map(|&(l, c)| [l, c])).collect::<Vec<u16>>()));
            let half = (n / 2) as u32;
            let (a, b) = (off, off + half);
            ifd.set(0x0044, u16s(&[2, a as u16, (a >> 16) as u16, b as u16, (b >> 16) as u16]));
            ifd.set(0x0045, u16s(&[2, 0, 0, W as u16 / 2, 0]));
            ifd.set(0x0046, u16s(&[2, (half * 8) as u16, ((half * 8) >> 16) as u16, (half * 8) as u16, ((half * 8) >> 16) as u16]));
            ifd.set(0x0047, u16s(&[2, W as u16 / 2, W as u16 / 2]));
            ifd.set(0x0048, u16s(&[2, H as u16, H as u16]));
        }
        ifd.set(t::MAKE, Value::Ascii("Panasonic".into()));
        let mut b = TiffWriter::new(ByteOrder::Little, false).write(&[ifd]).unwrap();
        b[..4].copy_from_slice(b"IIU\0");
        b
    };
    let off = build(0).len();
    let mut b = build(off as u32);
    if format == 8 {
        // a valid stream: the category-0 code `111110` over and over, each byte's bits from bit 0 up (every sample 0,
        // inside any bit depth)
        let bit = |k: usize| u8::from(k % 6 != 5);
        b.extend((0..n).map(|i| (0..8).fold(0u8, |a, j| a | bit(i * 8 + j) << j)));
    } else {
        b.extend((0..n).map(|i| (i * 89 % 253) as u8));
    }
    b
}

/// One RW2 per encoding with a sample decoder of its own (formats 4, 6 at 14 and 12 bits, 8, and 16-bit words).
fn rw2_formats() -> Vec<Vec<u8>> {
    vec![
        rw2_of(4, 12, (W * H).div_ceil(14) as usize * 16),
        rw2_of(6, 14, (W * H).div_ceil(11) as usize * 16),
        rw2_of(6, 12, (W * H).div_ceil(14) as usize * 16),
        rw2_of(8, 14, (W * H) as usize * 2),
        rw2_of(0, 12, (W * H) as usize * 2),
    ]
}

/// The RW2 samples decode as they are, so the mutations reach every format's sample decoder.
#[cfg(feature = "rw2")]
#[test]
fn rw2_samples_decode_unmutated() {
    for s in &rw2_formats() {
        let r = craft_raw::decode(s).unwrap();
        assert_eq!((r.width, r.height), (W as usize, H as usize));
    }
}

/// A Fujifilm RAF: header, records, raw block (LE TIFF whose IFD0 points to a 0xf000 raw IFD).
fn raf_file(w: u32, h: u32, bits: u32, strip: Vec<u8>, layout: Option<[u8; 36]>, jpeg: &[u8]) -> Vec<u8> {
    let mut block = b"II*\0\x08\0\0\0".to_vec();
    let sub_off: u32 = 8 + 2 + 12 + 4;
    block.extend_from_slice(&1u16.to_le_bytes());
    block.extend_from_slice(&[0x00, 0xf0, 13, 0, 1, 0, 0, 0]);
    block.extend_from_slice(&sub_off.to_le_bytes());
    block.extend_from_slice(&0u32.to_le_bytes());
    let n = 7u32;
    let wb_off = sub_off + 2 + 12 * n + 4;
    let strip_off = wb_off + 12;
    let entries: [(u16, u32, u32); 7] = [
        (0xf001, 1, w),
        (0xf002, 1, h),
        (0xf003, 1, bits),
        (0xf007, 1, strip_off),
        (0xf008, 1, strip.len() as u32),
        (0xf00a, 1, 64),
        (0xf00e, 3, wb_off),
    ];
    block.extend_from_slice(&(n as u16).to_le_bytes());
    for (tag, count, v) in entries {
        block.extend_from_slice(&tag.to_le_bytes());
        block.extend_from_slice(&4u16.to_le_bytes());
        block.extend_from_slice(&count.to_le_bytes());
        block.extend_from_slice(&v.to_le_bytes());
    }
    block.extend_from_slice(&0u32.to_le_bytes());
    for v in [300u32, 600, 450] {
        block.extend_from_slice(&v.to_le_bytes());
    }
    block.extend_from_slice(&strip);
    let mut recs: Vec<u8> = Vec::new();
    let mut nrec = 0u32;
    let mut add = |tag: u16, d: &[u8]| {
        recs.extend_from_slice(&tag.to_be_bytes());
        recs.extend_from_slice(&(d.len() as u16).to_be_bytes());
        recs.extend_from_slice(d);
        nrec += 1;
    };
    add(0x0100, &[(h >> 8) as u8, h as u8, (w >> 8) as u8, w as u8]);
    add(0x0110, &[0, 2, 0, 4]);
    add(0x0111, &[0, (h - 2) as u8, 0, (w - 4) as u8]);
    if let Some(l) = layout {
        add(0x0131, &l);
    }
    let mut dir = nrec.to_be_bytes().to_vec();
    dir.extend_from_slice(&recs);
    let mut out = b"FUJIFILMCCD-RAW 0201FF000000TEST".to_vec();
    out.resize(108, 0);
    let jpeg_off = 160u32;
    let dir_off = jpeg_off + jpeg.len() as u32;
    let raw_off = dir_off + dir.len() as u32;
    for (i, v) in [jpeg_off, jpeg.len() as u32, dir_off, dir.len() as u32, raw_off, block.len() as u32].iter().enumerate() {
        out[84 + i * 4..88 + i * 4].copy_from_slice(&v.to_be_bytes());
    }
    out.resize(160, 0);
    out.extend_from_slice(jpeg);
    out.extend_from_slice(&dir);
    out.extend_from_slice(&block);
    out
}

/// A RAF with an X-Trans layout and a stub JPEG.
fn raf() -> Vec<u8> {
    let strip: Vec<u8> = (0..(W * H * 2) as usize).map(|i| (i * 11) as u8).collect();
    let layout: [u8; 36] = std::array::from_fn(|i| (i % 3) as u8);
    raf_file(W, H, 16, strip, Some(layout), b"\xff\xd8\xff\xd9")
}

/// An Olympus ORF (TIFF with an `IIRO` magic) or Panasonic RW2 (`IIU\0`), raw image in IFD0.
fn magic_tiff(magic: &[u8; 4], make: &str, strip: Vec<u8>) -> Vec<u8> {
    let mut ifd = IfdBuilder::new();
    ifd.set(t::IMAGE_WIDTH, Value::Long(vec![W]));
    ifd.set(t::IMAGE_LENGTH, Value::Long(vec![H]));
    ifd.set(t::BITS_PER_SAMPLE, Value::Short(vec![16]));
    ifd.set(t::COMPRESSION, Value::Short(vec![1]));
    ifd.set(t::PHOTOMETRIC, Value::Short(vec![1]));
    ifd.set(t::MAKE, Value::Ascii(make.into()));
    ifd.set_image(ImageData::Strips { rows_per_strip: H, strips: vec![strip] });
    let mut b = TiffWriter::new(ByteOrder::Little, false).write(&[ifd]).unwrap();
    b[..4].copy_from_slice(magic);
    b
}

/// The measured compressed ORF header and independently hand-coded zero residuals. Contexts
/// reset each row: the first three pixels of each parity use four remainder bits, then two.
fn compressed_orf() -> Vec<u8> {
    let mut bits = Vec::new();
    for _ in 0..H {
        for x in 0..W {
            bits.extend([false; 3]);
            bits.push(true);
            bits.extend(std::iter::repeat_n(false, if x < 6 { 4 } else { 2 }));
        }
    }
    let mut strip = vec![0, 0, 0, 0, 1, 0, 0];
    strip.extend(bits.chunks(8).map(|chunk| chunk.iter().enumerate().fold(0u8, |v, (i, b)| v | (u8::from(*b) << (7 - i)))));
    magic_tiff(b"IIRO", "OLYMPUS", strip)
}

/// Collect synthetic raw containers for the shared truncation and corruption checks.
fn samples() -> Vec<Vec<u8>> {
    vec![
        cfa_tiff("SONY", 32767, 12, ByteOrder::Little),
        cfa_tiff("SONY", 1, 14, ByteOrder::Little),
        cfa_tiff("SONY", 32766, 14, ByteOrder::Little),
        magic_tiff(b"IIRO", "OLYMPUS IMAGING CORP.", (0..(W * H * 2) as usize).map(|i| (i * 13) as u8).collect()),
        compressed_orf(),
        raf(),
        rw2(),
        cr2(),
        cfa_tiff("NIKON CORPORATION", 1, 12, ByteOrder::Big),
        cfa_tiff("NIKON CORPORATION", 34713, 14, ByteOrder::Big),
        pef(1),
        pef(65535),
        cfa_tiff("SAMSUNG", 1, 12, ByteOrder::Little),
        compressed_srw(32770),
        compressed_srw(32772),
        compressed_srw(32773),
        cfa_tiff("SAMSUNG", 32769, 14, ByteOrder::Big),
        cfa_tiff("ACME", 1, 16, ByteOrder::Little),
    ]
    .into_iter()
    .chain(rw2_formats())
    .collect()
}

fn exercise(bytes: &[u8]) {
    let _ = craft_raw::probe(bytes);
    let _ = craft_raw::probe_info(bytes);
    let _ = craft_raw::embedded_preview(bytes);
    if let Ok(img) = craft_raw::decode(bytes) {
        assert!(img.validate().is_ok());
    }
}

#[test]
fn vendor_samples_truncated_at_every_length() {
    for s in samples() {
        exercise(&s);
        for n in (0..s.len()).step_by(3) {
            exercise(&s[..n]);
        }
    }
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 2000, .. ProptestConfig::default() })]

    #[test]
    fn mutated_vendor_files_never_panic(kind in any::<prop::sample::Index>(), flips in proptest::collection::vec((any::<usize>(), any::<u8>()), 1..16), cut in any::<usize>()) {
        let all = samples();
        let mut data = all[kind.index(all.len())].clone();
        let n = data.len();
        for (i, v) in flips {
            data[i % n] = v;
        }
        exercise(&data);
        exercise(&data[..cut % (n + 1)]);
    }
}
