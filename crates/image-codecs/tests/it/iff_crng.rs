//! Original generated ILBM/CRNG inputs, MIT OR Apache-2.0; see ATTRIBUTION.md.
//! Layout from EA ILBM (1986, CRNG update 1988), BMHD/CMAP/BODY/CRNG sections.
use craft_image_codecs::{CodecError, DecodeOptions, Limits, decode, decode_iff_indexed, iff_has_color_cycling};

fn chunk(bytes: &mut Vec<u8>, id: &[u8; 4], data: &[u8]) {
    bytes.extend_from_slice(id);
    bytes.extend_from_slice(&(data.len() as u32).to_be_bytes());
    bytes.extend_from_slice(data);
    if data.len() & 1 != 0 {
        bytes.push(0);
    }
}

fn finish(bytes: &mut [u8]) {
    let len = (bytes.len() - 8) as u32;
    bytes[4..8].copy_from_slice(&len.to_be_bytes());
}

fn form(properties: &[(&[u8; 4], &[u8])]) -> Vec<u8> {
    let mut bytes = b"FORM\0\0\0\0ILBM".to_vec();
    for (id, data) in properties {
        chunk(&mut bytes, id, data);
    }
    finish(&mut bytes);
    bytes
}

fn header(width: u16, height: u16, planes: u8, masking: u8, compression: u8) -> [u8; 20] {
    let mut h = [0; 20];
    h[..2].copy_from_slice(&width.to_be_bytes());
    h[2..4].copy_from_slice(&height.to_be_bytes());
    h[8..11].copy_from_slice(&[planes, masking, compression]);
    h[14..16].copy_from_slice(&[1, 1]);
    h
}

fn range(reserved: u16, rate: i16, flags: u16, low: u8, high: u8) -> [u8; 8] {
    let mut r = [0; 8];
    r[..2].copy_from_slice(&reserved.to_be_bytes());
    r[2..4].copy_from_slice(&rate.to_be_bytes());
    r[4..6].copy_from_slice(&flags.to_be_bytes());
    r[6..].copy_from_slice(&[low, high]);
    r
}

fn ordinary(ranges: &[[u8; 8]]) -> Vec<u8> {
    let mut bytes = b"FORM\0\0\0\0ILBM".to_vec();
    chunk(&mut bytes, b"BMHD", &header(2, 1, 1, 0, 0));
    chunk(&mut bytes, b"CMAP", &[3, 7, 11, 13, 17, 19]);
    for r in ranges {
        chunk(&mut bytes, b"CRNG", r);
    }
    chunk(&mut bytes, b"BODY", &[0x40, 0]);
    finish(&mut bytes);
    bytes
}

#[test]
fn iff_crng_records_retain_order_and_all_source_bits_before_body() {
    let records = [range(0x0906, 2730, 1, 20, 31), range(0, 36, 1, 3, 7), range(0xabcd, -32768, 0x8003, 7, 3), range(0, 1, 0, 0, 1)];
    let mut bytes = ordinary(&records);
    // A CRNG after BODY is not part of this image's cycling instructions,
    // even if its payload would be malformed before BODY.
    chunk(&mut bytes, b"CRNG", &[1]);
    finish(&mut bytes);
    let recovered = decode_iff_indexed(&bytes, &DecodeOptions::default()).unwrap();
    assert_eq!(recovered.color_ranges().iter().map(|r| r.raw_bytes()).collect::<Vec<_>>(), records);
    for (actual, raw) in recovered.color_ranges().iter().zip(records) {
        let rebuilt = range(actual.reserved(), actual.rate(), actual.flags(), actual.low(), actual.high());
        assert_eq!(rebuilt, raw, "typed fields preserve the full original record");
    }
    assert_eq!(recovered.image(), &decode(&bytes).unwrap());
}

#[test]
fn iff_crng_keeps_duplicate_color_indices_and_odd_width_compressed_mask_rows() {
    let (w, h, planes) = (17usize, 2usize, 8usize);
    let indices: Vec<u8> = (0..w * h).map(|i| if i % 3 == 0 { 255 } else { (i % 2) as u8 }).collect();
    let alpha: Vec<u8> = (0..w * h).map(|i| if i % 5 == 0 { 0 } else { 255 }).collect();
    let mut palette: Vec<u8> = (0..256u16).flat_map(|i| [i as u8, (i / 2) as u8, (255 - i) as u8]).collect();
    let first = [palette[0], palette[1], palette[2]];
    palette[3..6].copy_from_slice(&first);
    let mut stored = Vec::new();
    let mut packed = Vec::new();
    for y in 0..h {
        for plane in 0..=planes {
            let mut row = [0u8; 4];
            for x in 0..w {
                let i = y * w + x;
                let on = if plane == planes { alpha[i] != 0 } else { indices[i] & (1 << plane) != 0 };
                if on {
                    row[x / 8] |= 0x80 >> (x % 8);
                }
            }
            // Padding bits must not become recovered indices or mask pixels.
            row[2] |= 0x7f;
            row[3] = 0xa5;
            stored.extend_from_slice(&row);
            packed.push(0x80); // no-op followed by one four-byte literal plane row
            packed.push(3);
            packed.extend_from_slice(&row);
        }
    }
    let crng = range(0, 8192, 3, 0, 255);
    let mut previous = None;
    for (compression, body) in [(0, stored), (1, packed)] {
        let bmhd = header(w as u16, h as u16, planes as u8, 1, compression);
        let bytes = form(&[(b"BMHD", &bmhd), (b"CMAP", &palette), (b"CRNG", &crng), (b"BODY", &body)]);
        let recovered = decode_iff_indexed(&bytes, &DecodeOptions::default()).unwrap();
        assert_eq!(recovered.indices(), indices);
        assert_eq!(recovered.image(), &decode(&bytes).unwrap());
        assert_eq!(recovered.image().data().as_chunks::<4>().0.iter().map(|p| p[3]).collect::<Vec<_>>(), alpha);
        assert_eq!(recovered.source_palette(), Some(palette.as_slice()));
        assert_eq!(recovered.palette().concat(), palette);
        if let Some(before) = previous {
            assert_eq!(recovered, before, "compression must not change recovered source data");
        }
        previous = Some(recovered);
    }
}

#[test]
fn iff_crng_preserves_palette_absence_replacement_and_transparent_source_index() {
    let mut bmhd = header(2, 1, 2, 2, 0);
    bmhd[12..14].copy_from_slice(&3u16.to_be_bytes());
    let body = [0x40, 0, 0x40, 0]; // indices 0, 3
    let records = [range(0, 16384, 1, 0, 3)];
    let source = [4, 8, 12, 99]; // incomplete trailing CMAP entry is retained
    for cmap in [None, Some(&[][..]), Some(&source[..])] {
        let mut properties = vec![(b"BMHD", &bmhd[..])];
        if let Some(cmap) = cmap {
            properties.push((b"CMAP", &source[..]));
            properties.push((b"CMAP", cmap));
        }
        properties.extend([(b"CRNG", &records[0][..]), (b"BODY", &body[..])]);
        let bytes = form(&properties);
        let recovered = decode_iff_indexed(&bytes, &DecodeOptions::default()).unwrap();
        assert_eq!(recovered.source_palette(), cmap);
        assert_eq!(recovered.indices(), [0, 3]);
        assert_eq!(recovered.masking(), 2);
        assert_eq!(recovered.transparent_color(), 3);
        assert_eq!(recovered.image(), &decode(&bytes).unwrap());
        for (&index, pixel) in recovered.indices().iter().zip(recovered.image().data().as_chunks::<4>().0) {
            assert_eq!(&pixel[..3], &recovered.palette()[usize::from(index)]);
            assert_eq!(pixel[3] == 0, u16::from(index) == recovered.transparent_color());
        }
    }
}

#[test]
fn iff_crng_shares_one_allocation_budget_across_pixels_palettes_and_records() {
    let empty = ordinary(&[]);
    let records = [range(0, 8192, 1, 0, 1); 3];
    let with_records = ordinary(&records);
    let options = DecodeOptions { limits: Limits { max_alloc: 32, ..Limits::default() }, ..DecodeOptions::default() };
    assert!(decode_iff_indexed(&empty, &options).is_ok());
    assert!(matches!(decode_iff_indexed(&with_records, &options), Err(CodecError::LimitExceeded(_))));
    // Each individual allocation fits, but the aggregate does not.
    let enough = DecodeOptions { limits: Limits { max_alloc: 64, ..options.limits }, ..options };
    assert!(decode_iff_indexed(&with_records, &enough).is_ok());
}

#[test]
fn iff_crng_refuses_other_interpretations_without_changing_generic_still_decode() {
    let bmhd = header(2, 1, 1, 0, 0);
    // DEST scatters the one source plane into destination plane 1, so source
    // index 1 means color register 2. Raw source bits alone cannot represent
    // the intended palette indices or CRNG behavior without this mapping.
    let dest = [2, 0, 0, 2, 0, 0, 0, 3];
    // The published CLUT supplement can transform color channels even for
    // indexed ILBM. An inverse red table is not captured by CMAP alone.
    let mut clut = vec![0; 8];
    clut[3] = 1;
    clut.extend((0..=255u8).rev());
    for (id, data) in [
        (b"CAMG", &0x400u32.to_be_bytes()[..]),
        (b"PCHG", &[][..]),
        (b"DRNG", &[][..]),
        (b"CCRT", &[][..]),
        (b"CLUT", &clut[..]),
        (b"DEST", &dest[..]),
        // A declared direct-color interpretation must not silently become
        // palette indices, even when its payload cannot be interpreted here.
        (b"DCOL", &[][..]),
        // XBMI type 6 reverses black and white (source 0 is white, 1 is black).
        (b"XBMI", &[0, 6, 0, 72, 0, 72][..]),
    ] {
        let bytes = form(&[(b"BMHD", &bmhd), (id, data), (b"BODY", &[0x40, 0])]);
        assert!(decode(&bytes).is_ok());
        assert!(matches!(decode_iff_indexed(&bytes, &DecodeOptions::default()), Err(CodecError::Unsupported { .. })), "{id:?}");
    }
    for (planes, mode) in [(6, 0x800u32), (8, 0x800), (6, 0x80), (24, 0)] {
        let bmhd = header(2, 1, planes, 0, 0);
        let bytes = form(&[(b"BMHD", &bmhd), (b"CAMG", &mode.to_be_bytes()), (b"BODY", &[0; 48])]);
        assert!(decode(&bytes).is_ok());
        assert!(matches!(decode_iff_indexed(&bytes, &DecodeOptions::default()), Err(CodecError::Unsupported { .. })));
    }
    let mut pbm = form(&[(b"BMHD", &header(2, 1, 8, 0, 0)), (b"BODY", &[0, 1])]);
    pbm[8..12].copy_from_slice(b"PBM ");
    assert!(decode(&pbm).is_ok());
    assert!(matches!(decode_iff_indexed(&pbm, &DecodeOptions::default()), Err(CodecError::Unsupported { .. })));
}

#[test]
fn iff_crng_rejects_bad_record_lengths_and_hostile_containers_without_panics() {
    let bmhd = header(2, 1, 1, 0, 0);
    for payload in [&[][..], &[0; 7][..], &[0; 9][..]] {
        let bytes = form(&[(b"BMHD", &bmhd), (b"CRNG", payload), (b"BODY", &[0x40, 0])]);
        assert!(decode(&bytes).is_ok(), "generic still decode continues ignoring CRNG payloads");
        assert!(matches!(decode_iff_indexed(&bytes, &DecodeOptions::default()), Err(CodecError::Malformed { .. })));
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let bytes = ordinary(&[range(0x0906, 2730, 1, 0, 1)]);
        craft_media_testkit::hostile::hammer("indexed ILBM CRNG", &bytes, 64, |data| {
            let options = DecodeOptions { limits: Limits::new(128, 128, 4096, 32768), ..DecodeOptions::default() };
            let _ = decode_iff_indexed(data, &options);
        });
    }
}

#[test]
fn iff_crng_presence_query_reports_unsupported_records_without_decoding_pixels() {
    let bmhd = header(2, 1, 1, 0, 0);
    for id in [b"CRNG", b"DRNG", b"CCRT"] {
        // Payload interpretation and empty pixel data do not hide the declaration.
        let bytes = form(&[(b"BMHD", &bmhd), (id, &[1]), (b"BODY", &[])]);
        assert!(iff_has_color_cycling(&bytes).unwrap());
        assert!(decode_iff_indexed(&bytes, &DecodeOptions::default()).is_err());
    }
    let mut bytes = form(&[(b"BMHD", &bmhd), (b"BODY", &[0x40, 0])]);
    chunk(&mut bytes, b"CRNG", &[1]);
    finish(&mut bytes);
    assert!(!iff_has_color_cycling(&bytes).unwrap(), "post-BODY records do not describe the image");
    bytes.pop(); // container padding is still checked, even after BODY
    finish(&mut bytes);
    assert!(matches!(iff_has_color_cycling(&bytes), Err(CodecError::Malformed { .. })));
}
#[test]
fn drng_mixed_order_budget_and_truncation() {
    use craft_image_codecs::decode_iff_cycling;
    let h = header(2, 1, 1, 0, 0);
    let raw = [2, 3, 0, 36, 0, 8, 0, 1, 2, 0, 0xaa, 0xbb];
    let file = form(&[(b"BMHD", &h), (b"DRNG", &raw), (b"CRNG", &[0; 8]), (b"DRNG", &raw), (b"BODY", &[0x40, 0]), (b"DRNG", &[])]);
    let image = decode_iff_cycling(&file, &Default::default()).unwrap();
    let expected = [0u32.to_be_bytes().as_slice(), &12u32.to_be_bytes(), &raw, &1u32.to_be_bytes(), &12u32.to_be_bytes(), &raw].concat();
    assert_eq!(image.enhanced_ranges(), expected);
    assert_eq!(image.indices(), [0, 1]);
    let mut options = DecodeOptions::default();
    options.limits.max_alloc = expected.len() as u64;
    assert!(matches!(decode_iff_cycling(&file, &options), Err(CodecError::LimitExceeded(_))));
    for len in 0..10 {
        let bad = form(&[(b"BMHD", &h), (b"DRNG", &raw[..len]), (b"BODY", &[0, 0])]);
        assert!(matches!(decode_iff_cycling(&bad, &Default::default()), Err(CodecError::Malformed { .. })));
    }
}
