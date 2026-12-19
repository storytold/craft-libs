use craft_image_codecs::{ChannelLayout, CodecError, decode};

const STORED: &[u8] = include_bytes!("../fixtures/iff-ehb/ehb-stored.iff");
const RGB: &[u8] = include_bytes!("../fixtures/iff-ehb/ehb-stored.rgb");

#[test]
fn ehb_decodes_all_indices_across_padded_rows_in_both_encodings() {
    for bytes in [STORED, include_bytes!("../fixtures/iff-ehb/ehb-byterun1.iff"), include_bytes!("../fixtures/iff-ehb/ehb-extra-cmap.iff")] {
        let image = decode(bytes).unwrap();
        assert_eq!(image.dimensions(), (65, 2));
        assert_eq!(image.layout(), ChannelLayout::Rgb);
        assert_eq!(image.data(), RGB);
    }
    // Six planes alone must not imply EHB: ordinary indices 32..63 use CMAP entries.
    let control = decode(include_bytes!("../fixtures/iff-ehb/ordinary-control.iff")).unwrap();
    assert_eq!(control.data(), include_bytes!("../fixtures/iff-ehb/ordinary-control.rgb"));
}

#[test]
fn ehb_keeps_mask_alpha_and_compares_the_full_transparent_index() {
    for (bytes, expected) in [
        (&include_bytes!("../fixtures/iff-ehb/ehb-mask.iff")[..], &include_bytes!("../fixtures/iff-ehb/ehb-mask.rgba")[..]),
        (&include_bytes!("../fixtures/iff-ehb/ehb-transparent.iff")[..], &include_bytes!("../fixtures/iff-ehb/ehb-transparent.rgba")[..]),
    ] {
        let image = decode(bytes).unwrap();
        assert_eq!(image.layout(), ChannelLayout::Rgba);
        assert_eq!(image.data(), expected);
    }
}

fn chunk(bytes: &[u8], id: &[u8; 4]) -> usize {
    let mut pos = 12;
    while pos + 8 <= bytes.len() {
        if &bytes[pos..pos + 4] == id {
            return pos;
        }
        let len = u32::from_be_bytes(bytes[pos + 4..pos + 8].try_into().unwrap()) as usize;
        pos += 8 + len + (len & 1);
    }
    panic!("missing fixture chunk");
}

// Keep the outer FORM readable so the decoder reaches the damaged payload.
fn shorten_chunk(bytes: &mut Vec<u8>, id: &[u8; 4], size: usize) {
    let pos = chunk(bytes, id);
    let old = u32::from_be_bytes(bytes[pos + 4..pos + 8].try_into().unwrap()) as usize;
    assert!(size < old);
    bytes.splice(pos + 8 + size..pos + 8 + old + (old & 1), vec![0; size & 1]);
    bytes[pos + 4..pos + 8].copy_from_slice(&(size as u32).to_be_bytes());
    let len = (bytes.len() - 8) as u32;
    bytes[4..8].copy_from_slice(&len.to_be_bytes());
    craft_image_codecs::iff_has_color_cycling(bytes).unwrap();
}

#[test]
fn ehb_accepts_extended_camg_mode_ids() {
    // Real 32-bit PAL ModeIDs retain the EHB bit, including interlace (bit 2).
    for mode in [0x0002_1080u32, 0x0002_1084] {
        let mut bytes = STORED.to_vec();
        let camg = chunk(&bytes, b"CAMG");
        bytes[camg + 8..camg + 12].copy_from_slice(&mode.to_be_bytes());
        let image = decode(&bytes).unwrap();
        assert_eq!(image.dimensions(), (65, 2));
        assert_eq!(image.layout(), ChannelLayout::Rgb);
        assert_eq!(image.data(), RGB);
    }
}

#[test]
fn ehb_preserves_shifted_rgb4_palette_bytes_without_rescaling() {
    let mut bytes = STORED.to_vec();
    let cmap = chunk(&bytes, b"CMAP");
    // Every low nibble is zero: this must not trigger heuristic RGB4 rescaling.
    bytes[cmap + 8..cmap + 8 + 96].fill(0);
    bytes[cmap + 8..cmap + 14].copy_from_slice(&[0xf0, 0x70, 0x10, 0x10, 0xf0, 0x80]);
    let image = decode(&bytes).unwrap();
    assert_eq!(&image.data()[..6], &[240, 112, 16, 16, 240, 128]);
    assert_eq!(&image.data()[32 * 3..34 * 3], &[120, 56, 8, 8, 120, 64]);
}

#[test]
fn ehb_refuses_ambiguous_modes() {
    for (planes, kind, mode) in
        [(5, b"ILBM", 0x80u32), (24, b"ILBM", 0x80), (8, b"PBM ", 0x80), (6, b"ILBM", 0x880), (6, b"ILBM", 0x480), (6, b"ILBM", 0x4c0)]
    {
        let mut bytes = STORED.to_vec();
        bytes[28] = planes;
        bytes[8..12].copy_from_slice(kind);
        let camg = chunk(&bytes, b"CAMG");
        bytes[camg + 8..camg + 12].copy_from_slice(&mode.to_be_bytes());
        assert!(matches!(decode(&bytes), Err(CodecError::Unsupported { .. })));
    }
    // Pure six-plane HAM is now supported; iff_ham6 checks its complete pixel
    // output. The contradictory HAM + EHB case above must still be rejected.
}

#[test]
fn ehb_refuses_scanline_palettes_instead_of_returning_static_colors() {
    // Uncompressed PCHG 0.6: change register 0 to green on scanline 1.
    // CTBL/SHAM carry 16 RGB4 entries per row; SHAM starts with a version word.
    // These are recognized unsupported extensions, not reference-decoded fixtures.
    let pchg = [0, 0, 0, 1, 0, 1, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 8, 0x80, 0, 0, 0, 1, 0, 0, 0xf0];
    let ctbl = [0x0f, 0xff].repeat(32);
    let sham = [&[0, 0][..], ctbl.as_slice()].concat();
    for (tag, data) in [(b"PCHG", &pchg[..]), (b"CTBL", ctbl.as_slice()), (b"SHAM", sham.as_slice()), (b"DYCP", &[0; 12][..])] {
        let mut bytes = STORED.to_vec();
        let body = chunk(&bytes, b"BODY");
        let mut property = tag.to_vec();
        property.extend_from_slice(&(data.len() as u32).to_be_bytes());
        property.extend_from_slice(data);
        bytes.splice(body..body, property);
        let len = (bytes.len() - 8) as u32;
        bytes[4..8].copy_from_slice(&len.to_be_bytes());
        assert!(matches!(decode(&bytes), Err(CodecError::Unsupported { .. })), "{tag:?}");

        // The same property after BODY is superfluous and cannot change that image.
        let property: Vec<u8> = bytes.drain(body..body + 8 + data.len()).collect();
        bytes.extend_from_slice(&property);
        assert_eq!(decode(&bytes).unwrap().data(), RGB);
    }
}

#[test]
fn ehb_applies_half_brightness_to_default_palette_entries() {
    // CMAP permits missing entries. Keep the reader's black fallback for a short
    // palette and gray ramp for an absent palette, then derive the upper bank.
    for size in [0usize, 3, 31 * 3, 32 * 3 - 1] {
        let mut bytes = STORED.to_vec();
        shorten_chunk(&mut bytes, b"CMAP", size);
        let image = decode(&bytes).unwrap();
        assert_eq!(image.data().len(), RGB.len());
        for (position, (actual, source)) in image.data().as_chunks::<3>().0.iter().zip(RGB.as_chunks::<3>().0).enumerate() {
            let index = if position < 65 { position % 64 } else { (127 - (position - 65)) % 64 };
            let base = index % 32;
            if size == 0 {
                let gray = (base * 255 / 31) as u8;
                let expected = if index >= 32 { gray / 2 } else { gray };
                assert_eq!(*actual, [expected; 3]);
            } else if (base + 1) * 3 <= size {
                assert_eq!(actual, source);
            } else {
                assert_eq!(*actual, [0; 3]);
            }
        }
    }
    let mut bytes = STORED.to_vec();
    let cmap = chunk(&bytes, b"CMAP");
    bytes[cmap..cmap + 4].copy_from_slice(b"JUNK");
    let image = decode(&bytes).unwrap();
    for index in 0..32 {
        assert_eq!(image.data()[(index + 32) * 3], image.data()[index * 3] / 2);
    }
}

#[test]
fn damaged_ehb_rows_return_errors() {
    for bytes in [STORED, &include_bytes!("../fixtures/iff-ehb/ehb-byterun1.iff")[..]] {
        let mut bytes = bytes.to_vec();
        let body = chunk(&bytes, b"BODY");
        let len = u32::from_be_bytes(bytes[body + 4..body + 8].try_into().unwrap()) as usize;
        shorten_chunk(&mut bytes, b"BODY", len - 1);
        assert!(matches!(decode(&bytes), Err(CodecError::Malformed { .. })));
    }
    let mut bytes = include_bytes!("../fixtures/iff-ehb/ehb-byterun1.iff").to_vec();
    let body = chunk(&bytes, b"BODY");
    bytes[body + 8] = 0x81; // 128-byte repeat cannot fit a ten-byte plane row.
    assert!(matches!(decode(&bytes), Err(CodecError::Malformed { .. })));
    let mut bytes = STORED.to_vec();
    shorten_chunk(&mut bytes, b"CAMG", 2);
    assert!(matches!(decode(&bytes), Err(CodecError::Malformed { .. })));
}
