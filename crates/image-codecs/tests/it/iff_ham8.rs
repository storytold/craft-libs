use craft_image_codecs::{ChannelLayout, CodecError, decode};

const STORED: &[u8] = include_bytes!("../fixtures/iff-ham8/ham8-stored.iff");

#[test]
fn ham8_resets_each_row_and_retains_the_modified_components_low_bits() {
    // The hand-tabulated grid exercises all 64 direct registers, all three
    // modifications, nonzero held low bits, row resets and nonzero row padding.
    // HAM6's nibble expansion cannot satisfy this eight-plane specification.
    for bytes in [STORED, include_bytes!("../fixtures/iff-ham8/ham8-byterun1.iff")] {
        let image = decode(bytes).unwrap();
        assert_eq!(image.dimensions(), (17, 7));
        assert_eq!(image.layout(), ChannelLayout::Rgb);
        assert_eq!(image.data(), include_bytes!("../fixtures/iff-ham8/ham8-stored.rgb"));
    }
}

#[test]
fn ham8_invisible_commands_still_update_held_color() {
    // Both invisible updates and their following visible pixels are checked.
    // TransparentColor matches the full source code, not its six data bits.
    for (bytes, expected) in [
        (&include_bytes!("../fixtures/iff-ham8/ham8-mask.iff")[..], &include_bytes!("../fixtures/iff-ham8/ham8-mask.rgba")[..]),
        (&include_bytes!("../fixtures/iff-ham8/ham8-transparent.iff")[..], &include_bytes!("../fixtures/iff-ham8/ham8-transparent.rgba")[..]),
    ] {
        let image = decode(bytes).unwrap();
        assert_eq!(image.layout(), ChannelLayout::Rgba);
        assert_eq!(image.data(), expected);
    }
}

fn chunk(bytes: &[u8], id: &[u8; 4]) -> usize {
    let mut position = 12;
    while position + 8 <= bytes.len() {
        if &bytes[position..position + 4] == id {
            return position;
        }
        let len = u32::from_be_bytes(bytes[position + 4..position + 8].try_into().unwrap()) as usize;
        position += 8 + len + (len & 1);
    }
    panic!("missing fixture chunk");
}

fn update_form_size(bytes: &mut [u8]) {
    let len = (bytes.len() - 8) as u32;
    bytes[4..8].copy_from_slice(&len.to_be_bytes());
}

fn replace_chunk(bytes: &mut Vec<u8>, id: &[u8; 4], data: Option<&[u8]>) {
    let start = chunk(bytes, id);
    let len = u32::from_be_bytes(bytes[start + 4..start + 8].try_into().unwrap()) as usize;
    let mut replacement = Vec::new();
    if let Some(data) = data {
        replacement.extend_from_slice(id);
        replacement.extend_from_slice(&(data.len() as u32).to_be_bytes());
        replacement.extend_from_slice(data);
        if data.len() & 1 != 0 {
            replacement.push(0);
        }
    }
    bytes.splice(start..start + 8 + len + (len & 1), replacement);
    update_form_size(bytes);
}

fn with_palette(palette: Option<&[u8]>) -> Vec<u8> {
    let mut bytes = STORED.to_vec();
    replace_chunk(&mut bytes, b"CMAP", palette);
    bytes
}

#[test]
fn ham8_missing_palette_defaults_use_64_registers_and_seed_held_color() {
    // Explicitly supplying the fallback must be equivalent. Using the indexed
    // 256-entry ramp (or HAM6's 16-entry ramp) changes direct and modified pixels.
    let gray: Vec<u8> = (0..64).flat_map(|i| [(i * 255 / 63) as u8; 3]).collect();
    let expected = decode(&with_palette(Some(&gray))).unwrap();
    for palette in [None, Some(&[][..])] {
        assert_eq!(decode(&with_palette(palette)).unwrap().data(), expected.data());
    }
    let mut black_missing = vec![0; 64 * 3];
    black_missing[..3].copy_from_slice(&[23, 66, 109]);
    let expected = decode(&with_palette(Some(&black_missing))).unwrap();
    // An incomplete supplied register has the same black fallback as a missing one.
    assert_eq!(decode(&with_palette(Some(&[23, 66, 109, 201, 202]))).unwrap().data(), expected.data());
}

#[test]
fn eight_planes_without_a_ham_flag_remain_ordinary_palette_indices() {
    // A full palette makes every raw command distinct from its HAM interpretation.
    let palette: Vec<u8> = (0..=255).flat_map(|i| [i, 255 - i, i ^ 0x55]).collect();
    let mut bytes = with_palette(Some(&palette));
    replace_chunk(&mut bytes, b"CAMG", None);
    let manifest: serde_json::Value = serde_json::from_str(include_str!("../fixtures/iff-ham8/manifest.json")).unwrap();
    let mut expected = Vec::new();
    for row in manifest["command_rows"].as_array().unwrap() {
        for code in row.as_array().unwrap() {
            let index = code.as_u64().unwrap() as usize;
            expected.extend_from_slice(&palette[index * 3..index * 3 + 3]);
        }
    }
    assert_eq!(decode(&bytes).unwrap().data(), expected);
    // No CAMG and an explicit zero mode must agree.
    let body = chunk(&bytes, b"BODY");
    bytes.splice(body..body, *b"CAMG\0\0\0\x04\0\0\0\0");
    update_form_size(&mut bytes);
    assert_eq!(decode(&bytes).unwrap().data(), expected);
}

#[test]
fn ham8_does_not_silently_accept_conflicting_layouts_or_scanline_palettes() {
    // These guards must apply to HAM8 as well as the pre-existing HAM6 path.
    for (kind, mode) in [(b"PBM ", 0x800u32), (b"ILBM", 0xc00), (b"ILBM", 0x880)] {
        let mut bytes = STORED.to_vec();
        bytes[8..12].copy_from_slice(kind);
        replace_chunk(&mut bytes, b"CAMG", Some(&mode.to_be_bytes()));
        assert!(matches!(decode(&bytes), Err(CodecError::Unsupported { .. })));
    }
    for tag in [b"PCHG", b"CTBL", b"SHAM", b"DYCP"] {
        let mut bytes = STORED.to_vec();
        let body = chunk(&bytes, b"BODY");
        // Marker-only payload tests refusal, not support for these extensions.
        bytes.splice(body..body, [tag.as_slice(), &[0, 0, 0, 2, 0, 0]].concat());
        update_form_size(&mut bytes);
        assert!(matches!(decode(&bytes), Err(CodecError::Unsupported { .. })), "{tag:?}");
    }
}
