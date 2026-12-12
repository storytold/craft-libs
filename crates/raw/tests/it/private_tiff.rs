//! Synthetic containers plus optional CC0 raw.pixls.us files. See docs/private-tiff.md.
use craft_raw::{Limits, RawData, RawError, RawFormat, Rect, decode, decode_with, ljpeg, probe_info, probe_info_with};
use craft_tiff::{ByteOrder, IfdBuilder, ImageData, Tiff, TiffWriter, Value, tags as t};
use sha2::{Digest, Sha256};

fn image(w: u32, h: u32, planes: u16, data: Vec<Vec<u8>>) -> IfdBuilder {
    let mut i = IfdBuilder::new();
    i.set(t::IMAGE_WIDTH, Value::Long(vec![w]));
    i.set(t::IMAGE_LENGTH, Value::Long(vec![h]));
    i.set(t::BITS_PER_SAMPLE, Value::Short(vec![8; planes as usize]));
    i.set(t::SAMPLES_PER_PIXEL, Value::Short(vec![planes]));
    i.set(t::PHOTOMETRIC, Value::Short(vec![if planes == 1 { 1 } else { 2 }]));
    i.set_image(ImageData::Strips { rows_per_strip: h, strips: data });
    i
}

fn canon(stream: &[u8], end: bool, width: u32) -> Vec<u8> {
    canon_with_thumbnails(stream, end, width, 0)
}

fn canon_with_thumbnails(stream: &[u8], end: bool, width: u32, count: usize) -> Vec<u8> {
    let mut root = image(4, 2, 3, vec![vec![42; 24]]);
    root.set(t::MAKE, Value::Ascii("Canon".into()));
    let mut exif = IfdBuilder::new();
    exif.set(t::PIXEL_X_DIMENSION, Value::Long(vec![width]));
    exif.set(t::PIXEL_Y_DIMENSION, Value::Long(vec![12]));
    let mut note = IfdBuilder::new();
    note.set(0x81, Value::Long(vec![0]));
    if end {
        note.set(0x82, Value::Long(vec![0]));
    }
    let writer = TiffWriter::new(ByteOrder::Little, false);
    exif.set(t::MAKER_NOTE, Value::Undefined(writer.write(&[note]).unwrap()[8..].to_vec()));
    root.set_child(t::EXIF_IFD, exif);
    let mut images = vec![root];
    images.extend((0..count).map(|_| image(2, 1, 3, vec![vec![42; 6]])));
    let mut bytes = writer.write(&images).unwrap();
    let offset = Tiff::parse(&bytes).unwrap().exif().unwrap().get(t::MAKER_NOTE).unwrap().offset as usize;
    bytes.extend([0; 37]);
    let start = bytes.len() as u32;
    bytes[offset + 10..offset + 14].copy_from_slice(&start.to_le_bytes());
    bytes.extend(stream);
    if end {
        let stop = bytes.len() as u32;
        bytes[offset + 22..offset + 26].copy_from_slice(&stop.to_le_bytes());
        bytes.extend([0xff, 0xd8, 0xff, 0xd9]);
    }
    bytes
}

fn check_limits(bytes: &[u8], n: usize) {
    let mut limits = Limits::default();
    limits.max_samples = n - 1;
    assert!(matches!(decode_with(bytes, &limits), Err(RawError::Limit(_))));
    assert!(matches!(probe_info_with(bytes, &limits), Err(RawError::Limit(_))));
}

#[test]
fn canon_legacy_with_rgb_ifd3() {
    let pixels = vec![1234; 32 * 16];
    let stream = ljpeg::encode(&pixels, 32, 8, 2, 12, 1, 0);
    let b = canon_with_thumbnails(&stream, true, 24, 3);
    assert_eq!(craft_raw::probe(&b), Some(RawFormat::Cr2));
    assert_eq!(decode(&b).unwrap().data, RawData::U16(pixels));
    assert_eq!(probe_info(&b).unwrap().width, 32);
}

#[test]
fn canon_two_rows_per_scanline_and_absolute_end() {
    let pixels: Vec<_> = (0..32 * 16).map(|v| (v * 7) as u16).collect();
    let stream = ljpeg::encode(&pixels, 32, 8, 2, 12, 1, 0);
    for end in [false, true] {
        let bytes = canon(&stream, end, 24);
        let raw = decode(&bytes).unwrap();
        assert_eq!((raw.width, raw.height), (32, 16));
        assert_eq!(raw.crop, Rect::new(4, 2, 24, 12));
        assert_eq!(raw.data, RawData::U16(pixels.clone()));
        check_limits(&bytes, pixels.len());
        for cut in [0, stream.len() / 2, stream.len() - 2, stream.len() - 1] {
            assert!(decode(&canon(&stream[..cut], end, 24)).is_err());
        }
    }
    // A premature EOI (even with a real EOI later) must not supply
    // synthetic zero bits to finish the last predictors.
    let mut cut = stream.clone();
    let n = cut.len();
    cut[n - 6..n - 4].copy_from_slice(&[0xff, 0xd9]);
    assert!(decode(&canon(&cut, true, 24)).is_err());
    let mut file = canon(&stream, true, 24);
    let offset = Tiff::parse(&file).unwrap().exif().unwrap().get(t::MAKER_NOTE).unwrap().offset as usize;
    // Leave all the data in place, including EOI and the following
    // preview. The exclusive bound alone must stop the entropy reader.
    let end = u32::from_le_bytes(file[offset + 22..offset + 26].try_into().unwrap());
    file[offset + 22..offset + 26].copy_from_slice(&(end - 1).to_le_bytes());
    assert!(decode(&file).is_err());
    file[offset + 22..offset + 26].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(decode(&file).is_err());
    assert!(decode(&canon(&stream, true, 33)).is_err());
    assert!(decode(&canon(&ljpeg::encode(&pixels, 32, 16, 1, 12, 1, 0), false, 24)).is_err());
}

fn kodak(table: Vec<u16>, data: Vec<u8>, planar: bool) -> Vec<u8> {
    kodak_with_tag(table, data, planar, None)
}

fn kodak_with_tag(table: Vec<u16>, data: Vec<u8>, planar: bool, extra: Option<u16>) -> Vec<u8> {
    kodak_with_preview(table, data, planar, extra, None, false)
}

fn kodak_with_preview(table: Vec<u16>, data: Vec<u8>, planar: bool, extra: Option<u16>, jpeg: Option<u32>, tiled: bool) -> Vec<u8> {
    TiffWriter::new(ByteOrder::Little, false).write(&[kodak_root(table, data, planar, extra, jpeg, tiled)]).unwrap()
}

fn kodak_root(table: Vec<u16>, data: Vec<u8>, planar: bool, extra: Option<u16>, jpeg: Option<u32>, tiled: bool) -> IfdBuilder {
    let mut root = image(4, 2, 1, vec![vec![55; 8]]);
    if tiled {
        root.set_image(ImageData::Tiles { tile_width: 32, tile_height: 16, tiles: vec![vec![55; 512]] });
    }
    if let Some(offset) = jpeg {
        root.set(t::JPEG_INTERCHANGE_FORMAT, Value::Long(vec![offset]));
        root.set(t::JPEG_INTERCHANGE_FORMAT_LENGTH, Value::Long(vec![8]));
    }
    root.set(t::MAKE, Value::Ascii("KODAK".into()));
    root.set(t::NEW_SUBFILE_TYPE, Value::Long(vec![1]));
    root.set(0x123, Value::Short(table));
    if planar {
        let mut preview = image(4, 2, 3, vec![vec![55; 8]; 3]);
        preview.set(t::PLANAR_CONFIGURATION, Value::Short(vec![2]));
        root.add_sub_ifd(preview);
    }
    let mut sensor = image(32, 16, 1, vec![data]);
    if let Some(tag) = extra {
        sensor.set(tag, Value::Short(vec![2]));
    }
    sensor.set(t::NEW_SUBFILE_TYPE, Value::Long(vec![0]));
    root.add_sub_ifd(sensor);
    root
}

#[test]
fn kodak_uses_parent_curve_and_skips_rgb_planes() {
    let table: Vec<u16> = (0..256).map(|v| v * 30).collect();
    let data: Vec<u8> = (0..512).map(|i| i as u8).collect();
    let bytes = kodak(table.clone(), data.clone(), true);
    let raw = decode(&bytes).unwrap();
    assert_eq!(raw.data, RawData::U16(data.iter().map(|&v| table[v as usize]).collect()));
    assert_eq!(raw.level_sources.black, craft_raw::LevelSource::Fallback);
    assert_eq!(raw.level_sources.white, craft_raw::LevelSource::Metadata);
    assert_eq!((raw.white, raw.bits), (vec![7650.0], 13));
    assert_eq!(raw.active_area, Rect::new(2, 0, 28, 16));
    check_limits(&bytes, 512);
    assert!(decode(&kodak(table.clone(), data[..511].to_vec(), true)).is_err());
    assert!(decode(&kodak(table.clone(), data.clone(), false)).is_err());
    assert!(decode(&kodak(table[..255].to_vec(), data.clone(), true)).is_err());
    let mut broken = table;
    broken[4] = 0;
    assert!(decode(&kodak(broken, data, true)).is_err());
}

#[test]
fn public_sensor_buffers() {
    let Some(dir) = std::env::var_os("CRAFT_RAW_PRIVATE_TIFF_DIR") else { return };
    for (id, w, h, area, wb, hash) in [
        (
            1958,
            2496,
            1662,
            Rect::new(16, 6, 2464, 1648),
            Some([829. / 512., 1., 700. / 512.]),
            "ae88c83cbedb7ae0a1b2134a394074a4289e3696afef5c79e4cec7f5e597ee2d",
        ),
        (
            3194,
            4082,
            2718,
            Rect::new(8, 6, 4064, 2704),
            Some([807. / 512., 1., 632. / 512.]),
            "7481a1c264e097282cebae680fae766d81d937bd4a3d64996fb178cdd6c507e4",
        ),
        (2465, 1280, 1024, Rect::new(2, 0, 1276, 1024), None, "4f7b19d85abceba7b66776b06a166328902fc7844132db03ed80dcfef73844c5"),
    ] {
        let file = std::fs::read(std::path::Path::new(&dir).join(format!("{id}.TIF"))).unwrap();
        let raw = decode(&file).unwrap();
        let header = probe_info(&file).unwrap();
        assert_eq!((raw.width, raw.height), (w, h));
        assert_eq!(raw.format, if id == 2465 { RawFormat::KodakDcs } else { RawFormat::Cr2 });
        assert_eq!(raw.cfa.as_ref().unwrap().name(), "GRBG");
        assert_eq!(header.cfa, raw.cfa);
        assert_eq!(header.wb_multipliers, wb);
        assert_eq!(raw.wb_multipliers, wb);
        assert_eq!(header.crop, raw.crop);
        assert_eq!(header.active_area, raw.active_area);
        assert_eq!(Rect::new(raw.active_area.x + raw.crop.x, raw.active_area.y + raw.crop.y, raw.crop.width, raw.crop.height), area);
        assert_eq!(raw.white, vec![if id == 2465 { 7855. } else { 4095. }]);
        assert_eq!(raw.black.mean(), 0.);
        let RawData::U16(p) = raw.data else { panic!() };
        if id == 2465 {
            // Each preview byte is a direct site sample. Verify channel
            // order independently of the pinned hash, after linearization.
            let tiff = Tiff::parse(&file).unwrap();
            let rgb = &tiff.ifds[0].sub_ifds[0];
            let offsets = rgb.u64s(t::STRIP_OFFSETS).unwrap();
            let curve = raw.linearization_table.unwrap();
            assert!(raw.linearized);
            for (k, dx, dy) in [(0, 3, 4), (1, 4, 4), (2, 4, 5)] {
                for y in 0..128 {
                    for x in 0..160 {
                        let code = file[offsets[k] as usize + y * 160 + x];
                        assert_eq!(p[(8 * y + dy) * w + 8 * x + dx], curve[code as usize]);
                    }
                }
            }
        }
        let mut digest = Sha256::new();
        for chunk in p.chunks(8192) {
            digest.update(chunk.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<_>>());
        }
        assert_eq!(format!("{:x}", digest.finalize()), hash);
    }
}

#[test]
fn canon_respects_the_declared_note_extent() {
    let stream = ljpeg::encode(&[1024; 512], 32, 8, 2, 12, 1, 0);
    let mut bytes = canon(&stream, true, 24);
    let exif = Tiff::parse(&bytes).unwrap().exif().unwrap().offset as usize;
    let dir = craft_tiff::directory_entries(&bytes, exif as u64, ByteOrder::Little, false, 3).unwrap();
    let at = dir.positions().find(|&i| bytes[i..i + 2] == t::MAKER_NOTE.to_le_bytes()).unwrap();
    // Neither the start nor end field belongs to the shortened note.
    bytes[at + 4..at + 8].copy_from_slice(&8u32.to_le_bytes());
    assert!(probe_info(&bytes).is_err());
    assert!(decode(&bytes).is_err());
}

#[test]
fn canon_accepts_marker_fill_without_swallowing_another_scan() {
    let pixels = [1024; 512];
    let mut stream = ljpeg::encode(&pixels, 32, 8, 2, 12, 1, 0);
    stream.insert(stream.len() - 2, 0xff);
    assert_eq!(decode(&canon(&stream, true, 24)).unwrap().data, RawData::U16(pixels.to_vec()));
    let last = stream.len() - 1;
    stream[last] = 0xda;
    stream.extend([0xff, 0xd9]);
    assert!(decode(&canon(&stream, true, 24)).is_err());
}

#[test]
fn canon_probe_and_decode_agree_on_unsupported_restart_intervals() {
    let mut stream = ljpeg::encode(&[1024; 512], 32, 8, 2, 12, 1, 0);
    stream.splice(2..2, [0xff, 0xdd, 0, 4, 0, 1]);
    let bytes = canon(&stream, true, 24);
    assert!(decode(&bytes).is_err());
    assert!(probe_info(&bytes).is_err());
}

#[test]
fn kodak_jpeg_may_share_the_preview_but_not_sensor_bytes() {
    let file = |offset| kodak_with_preview((0..256).collect(), vec![7; 512], true, None, Some(offset), false);
    let tif = Tiff::parse(&file(0)).unwrap();
    let root = &tif.ifds[0];
    let off = root.sub_ifds[1].u32(t::STRIP_OFFSETS).unwrap();
    assert!(decode(&file(root.u32(t::STRIP_OFFSETS).unwrap())).is_ok());
    for start in [off - 4, off, off + 128] {
        assert!(decode(&file(start)).is_err());
        assert!(probe_info(&file(start)).is_err());
    }
}

#[test]
fn kodak_sensor_cannot_alias_the_previews() {
    let bytes = kodak((0..256).collect(), vec![7; 512], true);
    let tiff = Tiff::parse(&bytes).unwrap();
    let root = &tiff.ifds[0];
    let at = root.sub_ifds[1].get(t::STRIP_OFFSETS).unwrap().offset as usize;
    for off in [0, root.u32(t::STRIP_OFFSETS).unwrap(), root.sub_ifds[0].u32(t::STRIP_OFFSETS).unwrap()] {
        let mut broken = bytes.clone();
        broken[at..at + 4].copy_from_slice(&off.to_le_bytes());
        assert!(decode(&broken).is_err(), "offset {off}");
        assert!(probe_info(&broken).is_err());
    }
}

#[test]
fn kodak_requires_plain_unsigned_codes() {
    for tag in [t::FILL_ORDER, t::SAMPLE_FORMAT, t::PREDICTOR] {
        let file = kodak_with_tag((0..256).collect(), vec![7; 512], true, Some(tag));
        assert!(decode(&file).is_err(), "{tag}");
        assert!(probe_info(&file).is_err());
    }
}

#[test]
fn canon_ignores_a_white_balance_pointer_outside_the_note() {
    let stream = ljpeg::encode(&[1024; 512], 32, 8, 2, 12, 1, 0);
    let mut file = canon(&stream, true, 24);
    let at = Tiff::parse(&file).unwrap().exif().unwrap().get(t::MAKER_NOTE).unwrap().offset as usize;
    // Replace the optional preview offset with a complete, plausible WB
    // table stored beyond the end of the note.
    let ptr = file.len() as u32;
    file[at + 14..at + 16].copy_from_slice(&0xa4u16.to_le_bytes());
    file[at + 16..at + 18].copy_from_slice(&3u16.to_le_bytes());
    file[at + 18..at + 22].copy_from_slice(&576u32.to_le_bytes());
    file[at + 22..at + 26].copy_from_slice(&ptr.to_le_bytes());
    file.extend([1024u16, 512, 768].repeat(192).into_iter().flat_map(u16::to_le_bytes));
    assert_eq!(probe_info(&file).unwrap().wb_multipliers, None);
    assert_eq!(decode(&file).unwrap().wb_multipliers, None);
}

#[test]
fn kodak_tiled_preview_must_be_disjoint() {
    let mut bytes = kodak_with_preview((0..256).collect(), vec![7; 512], true, None, None, true);
    assert!(decode(&bytes).is_ok());
    let tiff = Tiff::parse(&bytes).unwrap();
    let root = &tiff.ifds[0];
    let at = root.sub_ifds[1].get(t::STRIP_OFFSETS).unwrap().offset as usize;
    bytes[at..at + 4].copy_from_slice(&root.u32(t::TILE_OFFSETS).unwrap().to_le_bytes());
    assert!(probe_info(&bytes).is_err());
    assert!(decode(&bytes).is_err());
}

#[test]
fn kodak_sensor_cannot_alias_a_later_top_level_preview() {
    let root = kodak_root((0..256).collect(), vec![7; 512], true, None, None, false);
    let bytes = TiffWriter::new(ByteOrder::Little, false).write(&[root, image(32, 16, 1, vec![vec![9; 512]])]).unwrap();
    assert!(decode(&bytes).is_ok());
    let tiff = Tiff::parse(&bytes).unwrap();
    let (root, later) = (&tiff.ifds[0], &tiff.ifds[1]);
    let sensor = root.sub_ifds[1].get(t::STRIP_OFFSETS).unwrap().offset as usize;
    let thumbnail = root.get(t::STRIP_OFFSETS).unwrap().offset as usize;
    // Previews may share bytes with one another.
    let mut shared = bytes.clone();
    shared[thumbnail..thumbnail + 4].copy_from_slice(&later.u32(t::STRIP_OFFSETS).unwrap().to_le_bytes());
    assert!(decode(&shared).is_ok());
    let mut broken = bytes.clone();
    broken[sensor..sensor + 4].copy_from_slice(&later.u32(t::STRIP_OFFSETS).unwrap().to_le_bytes());
    assert!(probe_info(&broken).is_err());
    assert!(decode(&broken).is_err());
}
