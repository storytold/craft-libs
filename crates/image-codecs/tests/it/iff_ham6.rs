use craft_image_codecs::{ChannelLayout, CodecError, decode};

const STORED: &[u8] = include_bytes!("../fixtures/iff-ham6/ham6-stored.iff");

#[test]
fn ham6_resets_each_scanline_and_holds_the_other_components() {
    // Hand-tabulated specification pixels: each first pixel modifies palette 0;
    // later commands exercise all channels, endpoints, and direct palette resets.
    for bytes in [STORED, include_bytes!("../fixtures/iff-ham6/ham6-byterun1.iff")] {
        let image = decode(bytes).unwrap();
        assert_eq!(image.dimensions(), (17, 4));
        assert_eq!(image.layout(), ChannelLayout::Rgb);
        assert_eq!(image.data(), include_bytes!("../fixtures/iff-ham6/ham6-stored.rgb"));
    }
}

#[test]
fn ham6_transparent_pixels_still_modify_the_held_color() {
    // Invisible red/blue updates affect the next visible pixel. TransparentColor
    // compares the full six-bit source code, not its palette nibble or resulting RGB.
    for (bytes, expected) in [
        (&include_bytes!("../fixtures/iff-ham6/ham6-mask.iff")[..], &include_bytes!("../fixtures/iff-ham6/ham6-mask.rgba")[..]),
        (&include_bytes!("../fixtures/iff-ham6/ham6-transparent.iff")[..], &include_bytes!("../fixtures/iff-ham6/ham6-transparent.rgba")[..]),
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

fn replace_palette(palette: Option<&[u8]>) -> Vec<u8> {
    let mut bytes = STORED.to_vec();
    let start = chunk(&bytes, b"CMAP");
    let len = u32::from_be_bytes(bytes[start + 4..start + 8].try_into().unwrap()) as usize;
    let mut replacement = Vec::new();
    if let Some(palette) = palette {
        replacement.extend_from_slice(b"CMAP");
        replacement.extend_from_slice(&(palette.len() as u32).to_be_bytes());
        replacement.extend_from_slice(palette);
        if palette.len() & 1 != 0 {
            replacement.push(0);
        }
    }
    bytes.splice(start..start + 8 + len + (len & 1), replacement);
    let len = (bytes.len() - 8) as u32;
    bytes[4..8].copy_from_slice(&len.to_be_bytes());
    bytes
}

#[test]
fn ham6_palette_defaults_feed_both_direct_and_modify_commands() {
    // Preserve the reader's grayscale/black fallback policy as an equivalence:
    // supplying those fallback registers must not change the recovered image.
    let gray: Vec<u8> = (0..16).flat_map(|i| [i * 17; 3]).collect();
    let expected = decode(&replace_palette(Some(&gray))).unwrap();
    for palette in [None, Some(&[][..])] {
        assert_eq!(decode(&replace_palette(palette)).unwrap().data(), expected.data());
    }
    let mut black_missing = vec![0; 16 * 3];
    black_missing[..3].copy_from_slice(&[23, 67, 109]);
    let expected = decode(&replace_palette(Some(&black_missing))).unwrap();
    // One complete register, then an incomplete one: it also defaults to black.
    assert_eq!(decode(&replace_palette(Some(&[23, 67, 109, 201, 202]))).unwrap().data(), expected.data());
}

#[test]
fn ham6_does_not_misinterpret_other_ham_layouts() {
    // Eight-plane HAM now has complete positive coverage in iff_ham8.
    for (planes, kind, mode) in [(7, b"ILBM", 0x800u32), (5, b"ILBM", 0x800), (8, b"PBM ", 0x800), (6, b"ILBM", 0xc00)] {
        let mut bytes = STORED.to_vec();
        let header = chunk(&bytes, b"BMHD");
        bytes[header + 16] = planes;
        bytes[8..12].copy_from_slice(kind);
        let camg = chunk(&bytes, b"CAMG");
        bytes[camg + 8..camg + 12].copy_from_slice(&mode.to_be_bytes());
        assert!(matches!(decode(&bytes), Err(CodecError::Unsupported { .. })));
    }
    // Contradictory HAM + EHB is already covered by iff_ehb::ehb_refuses_ambiguous_modes.
}

#[test]
fn ham6_scanline_palette_extensions_are_not_silently_flattened() {
    for tag in [b"PCHG", b"CTBL", b"SHAM", b"DYCP"] {
        let mut bytes = STORED.to_vec();
        let body = chunk(&bytes, b"BODY");
        // Recognition must reject the extension before pretending CMAP is sufficient.
        let property = [tag.as_slice(), &[0, 0, 0, 2, 0, 0]].concat();
        bytes.splice(body..body, property);
        let len = (bytes.len() - 8) as u32;
        bytes[4..8].copy_from_slice(&len.to_be_bytes());
        assert!(matches!(decode(&bytes), Err(CodecError::Unsupported { .. })), "{tag:?}");
    }
}
