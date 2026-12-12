use super::*;
use craft_tiff::{IfdBuilder, ImageData, TiffWriter, Value};

// Independent writer using literal codewords, then T.81 magnitude bits.
fn stream(deltas: impl IntoIterator<Item = i32>) -> Vec<u8> {
    let mut text = String::new();
    for d in deltas {
        let n = (32 - d.unsigned_abs().leading_zeros()) as usize;
        text.push_str(
            ["011", "11", "10", "010", "001", "0001", "00001", "000001", "0000001", "00000001", "000000001", "0000000001", "00000000001"][n],
        );
        if n != 0 {
            let v = if d < 0 { d + (1 << n) - 1 } else { d };
            text.push_str(&format!("{v:0n$b}"));
        }
    }
    text.push_str("000000000000000000000001");
    while !text.len().is_multiple_of(32) {
        text.push('0');
    }
    text.as_bytes().as_chunks::<8>().0.iter().map(|row| row.iter().fold(0, |v, b| 2 * v + (b - b'0'))).collect()
}

fn file(w: u32, h: u32, strip: Vec<u8>) -> Vec<u8> {
    tagged(w, h, strip, 0x7000, Value::Short(vec![3]))
}

fn tagged(w: u32, h: u32, strip: Vec<u8>, tag: u16, value: Value) -> Vec<u8> {
    let mut raw = IfdBuilder::new();
    raw.set(t::MAKE, Value::Ascii("SONY".into()));
    raw.set(t::IMAGE_WIDTH, Value::Long(vec![w]));
    raw.set(t::IMAGE_LENGTH, Value::Long(vec![h]));
    raw.set(t::BITS_PER_SAMPLE, Value::Short(vec![12]));
    raw.set(t::SAMPLES_PER_PIXEL, Value::Short(vec![1]));
    raw.set(t::PHOTOMETRIC, Value::Short(vec![photometric::CFA]));
    raw.set(t::COMPRESSION, Value::Short(vec![32767]));
    raw.set(0x7000, Value::Short(vec![3]));
    raw.set(tag, value);
    raw.set_image(ImageData::Strips { rows_per_strip: h, strips: vec![strip] });
    TiffWriter::default().write(&[raw]).unwrap()
}

#[test]
fn compression_variant_must_be_one_short() {
    for tag in [Value::Short(vec![3, 2]), Value::Undefined(vec![3]), Value::Long(vec![3])] {
        let src = tagged(2, 4, stream([1; 24]), 0x7000, tag);
        for mode in [Mode::Header, Mode::Full] {
            assert!(decode(&src, mode, &Limits::default()).is_err());
        }
    }
}

#[test]
fn fixed_size_cannot_override_a_conflicting_variant() {
    for (w, h, variant) in [(8, 6, 9), (8, 6, 1), (4, 4, 2)] {
        let strip = stream(vec![0; w * (h + 8)]);
        let src = tagged(w as u32, h as u32, strip, 0x7000, Value::Short(vec![variant]));
        for mode in [Mode::Header, Mode::Full] {
            assert!(decode(&src, mode, &Limits::default()).is_err(), "variant {variant}");
        }
    }
}

#[test]
fn inconsistent_type3_layout_is_rejected_by_both_paths() {
    for tag in [t::SAMPLES_PER_PIXEL, t::BITS_PER_SAMPLE, t::SAMPLE_FORMAT] {
        let src = tagged(2, 4, stream([1; 24]), tag, Value::Short(vec![if tag == t::BITS_PER_SAMPLE { 12 } else { 1 }; 1024]));
        for mode in [Mode::Header, Mode::Full] {
            assert!(decode(&src, mode, &Limits::default()).is_err());
        }
    }
    for (tag, value) in [(t::SAMPLES_PER_PIXEL, 0), (t::PREDICTOR, 2), (t::PLANAR_CONFIGURATION, 9), (t::COMPRESSION, 1)] {
        let src = tagged(2, 4, stream([1; 24]), tag, Value::Short(vec![value]));
        for mode in [Mode::Header, Mode::Full] {
            assert!(decode(&src, mode, &Limits::default()).is_err(), "tag {tag}");
        }
    }
}

#[test]
fn predictor_crosses_parities_extra_rows_and_columns() {
    let src = file(2, 4, stream([1; 24]));
    let im = decode(&src, Mode::Full, &Limits::default()).unwrap();
    assert_eq!(im.data, RawData::U16(vec![13, 1, 19, 7, 14, 2, 20, 8]));
    assert_eq!((im.bits, im.black.mean(), im.white[0]), (12, 0., 4095.));
}

#[test]
fn tag_takes_priority_over_arw2_and_packed_lengths() {
    for (w, h, size) in [(8, 6, 48), (4, 4, 24)] {
        let strip = stream(vec![0; w * (h + 8)]);
        assert_eq!(strip.len(), size);
        let src = file(w as u32, h as u32, strip);
        let im = decode(&src, Mode::Full, &Limits::default()).unwrap();
        assert_eq!(im.bits, 12);
        assert_eq!(im.data, RawData::U16(vec![0; w * h]));
        assert!(matches!(decode(&src, Mode::Header, &Limits { max_samples: w * h - 1, ..Default::default() }), Err(RawError::Limit(_))));
    }
}

#[test]
fn reject_predictor_excursions_and_invalid_tail() {
    let mut missing = stream([0; 24]);
    missing.pop();
    let mut bad_pad = stream([2; 24]);
    *bad_pad.last_mut().unwrap() = 1;
    let mut extra = stream([0; 24]);
    extra.extend([0; 4]);
    for strip in [missing, bad_pad, extra, stream([0; 23]), stream([0; 25]), stream([-1; 24]), stream([2048; 24]), vec![0; 12]] {
        assert!(decode(&file(2, 4, strip), Mode::Full, &Limits::default()).is_err());
    }
}

#[test]
fn all_magnitudes_both_signs_and_unaligned_end() {
    let mut deltas = vec![0; 40];
    for n in 1..=12 {
        let d = (1 << n) - 1;
        deltas[2 * n - 2] = d;
        deltas[2 * n - 1] = -d;
    }
    let im = decode(&file(2, 12, stream(deltas)), Mode::Full, &Limits::default()).unwrap();
    let RawData::U16(v) = im.data else { panic!() };
    assert_eq!(v[1], 1);
    assert_eq!(v[3], 63);
    assert_eq!(v[0], 2047);
    assert_eq!(v[8], 4095);
}

#[test]
fn strip_bounds_are_checked_before_allocation() {
    for (w, h) in [(u32::MAX, 4), (2, 3), (65536, 65536), (4096, 4096)] {
        let f = file(w, h, stream([0; 24]));
        for mode in [Mode::Header, Mode::Full] {
            assert!(decode(&f, mode, &Limits::default()).is_err());
        }
    }
    let mut f = file(2, 4, stream([0; 24]));
    let tiff = Tiff::parse(&f).unwrap();
    let start = tiff.ifds[0].u32(t::STRIP_OFFSETS).unwrap() as usize;
    f.truncate(start + 11);
    assert!(decode(&f, Mode::Full, &Limits::default()).is_err());
}

/// Original CC0 files named by numeric ID. The hashes are for the
/// independent bit-string reconstruction in docs/arw_type3.py.
#[test]
#[ignore = "requires CRAFT_RAW_ARW3_DIR"]
fn paired_type3_files() {
    use crate::sparse::{HeaderPlan, Ranges, header_plan};
    use sha2::{Digest, Sha256};
    let dir = std::path::PathBuf::from(std::env::var_os("CRAFT_RAW_ARW3_DIR").unwrap());
    for (id, sha) in [
        ("2053", "61a6b1f0e5c19b99a8003c5c78654dfb46b426808f4b9a3d0c7546261b87945b"),
        ("2271", "6b535f43d91966c9d26d01fdbd9c11a71ea335f39c080231ae4a40648aa7b8f7"),
        ("2448", "e35ac343efc169c5b3f590c97302aef96cef3797b15cf80c34b58f6edb02c92d"),
        ("2497", "515f01c2caf2c13182701b2157c154282d98863a6af982404fd844bc6d440914"),
        ("2730", "934222531195daf6c7067fe655e2c1ce0dd563cfaae7c3ca91bbd6b86de9fe1f"),
        ("5346", "077a3e17b2df15d187cc6e1e364b5aae4e3e5f04c695953adcd24bed09ff1725"),
    ] {
        let src = std::fs::read(dir.join(id)).unwrap();
        let tiff = Tiff::parse(&src).unwrap();
        let sr = crate::sr2::SubIfd::read(&src, &tiff.ifds[0], tiff.order).unwrap();
        let frame = crate::decode(&src).unwrap();
        let meta = crate::probe_info(&src).unwrap();
        let mut sparse = vec![0; src.len()];
        let mut loaded = Ranges::new();
        loop {
            match header_plan(&sparse, &loaded) {
                HeaderPlan::Need(r) => {
                    let before = loaded.total();
                    for &(a, b) in r.spans() {
                        let range = a as usize..b as usize;
                        sparse[range.clone()].copy_from_slice(&src[range]);
                        loaded.insert(a, b);
                    }
                    assert!(loaded.total() > before);
                }
                HeaderPlan::Ready => break,
                HeaderPlan::Whole(reason) => panic!("{reason}"),
            }
        }
        assert!(loaded.total() < src.len() as u64 / 2);
        assert_eq!(crate::probe_info(&sparse).unwrap(), meta);
        assert_eq!(meta, frame.info());
        assert_eq!(Some(frame.crop), sr2_old_crop(&sr, frame.width, frame.height));
        assert_eq!(frame.wb_multipliers, rggb_gains(&sr.shorts(WB_RGGB).unwrap()));
        assert_eq!(frame.black.mean(), if id == "2271" { 4.0 } else { 0.0 });
        assert_eq!(frame.level_sources.black, crate::LevelSource::Metadata);
        assert_eq!(frame.white[0], 4095.0);
        assert_eq!(frame.cfa.unwrap().name(), "RGGB");
        let RawData::U16(data) = frame.data else { panic!() };
        let mut hash = Sha256::new();
        for row in data.chunks_exact(frame.width) {
            hash.update(row.iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<_>>());
        }
        assert_eq!(format!("{:x}", hash.finalize()), sha, "{id}");
    }
}

#[test]
fn signed_differences_cannot_read_past_the_strip() {
    let strip = stream((0..192).map(|i| if i % 2 == 0 { 4095 } else { -4095 }));
    let f = file(8, 16, strip.clone());
    let info = Tiff::parse(&f).unwrap().ifds[0].image().unwrap();
    for cut in 0..strip.len() {
        let mut layout = info.clone();
        layout.byte_counts[0] = cut as u64;
        assert!(type3::decode(&strip[..cut], &layout, Mode::Full, &Limits::default()).is_err());
    }
    let mut changed = strip.clone();
    for i in 0..8 * strip.len() {
        changed[i / 8] ^= 1 << (i % 8);
        if let Ok(data) = type3::decode(&changed, &info, Mode::Full, &Limits::default()) {
            // This coding has no checksum. A mutation can be another legal image.
            assert_eq!(data.len(), 128);
            assert!(data.iter().all(|&v| v <= 4095));
        }
        changed[i / 8] ^= 1 << (i % 8);
    }
}

#[test]
fn unreadable_variant_cannot_fall_back_to_size() {
    let mut bytes = tagged(8, 6, stream([1; 112]), STRIP_VARIANT, Value::Short(vec![3; 3]));
    let t = Tiff::parse(&bytes).unwrap();
    let raw = raw_ifd(&t).unwrap();
    let dir = craft_tiff::directory_entries(&bytes, raw.offset, t.order, t.bigtiff, 100).unwrap();
    let pos = dir.positions().find(|&p| t.order.read_u16(&bytes, p) == Some(STRIP_VARIANT)).unwrap();
    bytes[pos + 8..pos + 12].fill(0xff);
    for mode in [Mode::Full, Mode::Header] {
        assert!(decode(&bytes, mode, &Limits::default()).is_err());
    }
}

#[test]
fn variant_scan_stops_at_the_tiff_directory_limit() {
    let mut bytes = file(8, 6, stream([1; 112]));
    let t = Tiff::parse(&bytes).unwrap();
    let raw = raw_ifd(&t).unwrap();
    let dir = craft_tiff::directory_entries(&bytes, raw.offset, t.order, false, 100).unwrap();
    let pos = dir.positions().find(|&p| t.order.read_u16(&bytes, p) == Some(STRIP_VARIANT)).unwrap();
    bytes[pos..pos + 2].fill(0);
    let off = raw.offset as usize;
    let count = craft_tiff::ParseOptions::default().max_entries + 1;
    bytes[off..off + 2].copy_from_slice(&(count as u16).to_le_bytes());
    bytes.resize(off + 2 + 12 * count + 4, 0);
    let t = Tiff::parse(&bytes).unwrap();
    let raw = raw_ifd(&t).unwrap();
    assert!(strip_variant(&bytes, &t, raw).is_err());
}
