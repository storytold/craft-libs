//! Container behavior from EA IFF 85 and ILBM Standard Properties / Appendix A.
use craft_image_codecs::{CodecError, DecodeOptions, Format, caps, decode, decode_iff_cycling, decode_iff_indexed};

const PALETTE: &[u8] = &[7, 11, 17, 31, 47, 63];
const PLANAR: &[u8] = &[0x40, 0]; // Two pixels with indices 0, 1.

fn header(width: u16, planes: u8) -> Vec<u8> {
    let mut data = vec![0; 20];
    data[..2].copy_from_slice(&width.to_be_bytes());
    data[2..4].copy_from_slice(&1u16.to_be_bytes());
    data[8] = planes;
    data[14..16].copy_from_slice(&[1, 1]);
    data
}

fn append_chunk(bytes: &mut Vec<u8>, id: &[u8; 4], data: &[u8]) {
    bytes.extend_from_slice(id);
    bytes.extend_from_slice(&(data.len() as u32).to_be_bytes());
    bytes.extend_from_slice(data);
    if data.len() & 1 != 0 {
        bytes.push(0);
    }
}

fn set_form_size(bytes: &mut [u8]) {
    let len = (bytes.len() - 8) as u32;
    bytes[4..8].copy_from_slice(&len.to_be_bytes());
}

fn form(kind: &[u8; 4], properties: &[(&[u8; 4], &[u8])]) -> Vec<u8> {
    let mut bytes = b"FORM\0\0\0\0".to_vec();
    bytes.extend_from_slice(kind);
    for (id, data) in properties {
        append_chunk(&mut bytes, id, data);
    }
    set_form_size(&mut bytes);
    bytes
}

fn ordinary() -> Vec<u8> {
    form(b"ILBM", &[(b"BMHD", &header(2, 1)), (b"CMAP", PALETTE), (b"BODY", PLANAR)])
}

#[test]
fn indexed_and_cycling_decoders_respect_iff_read_support() {
    let bytes = ordinary();
    let opts = DecodeOptions::default();
    for result in [decode_iff_indexed(&bytes, &opts), decode_iff_cycling(&bytes, &opts)] {
        if caps(Format::Iff).read {
            assert_eq!(result.unwrap().indices(), [0, 1]);
        } else {
            assert!(matches!(result, Err(CodecError::Unsupported { format: Format::Iff, .. })));
        }
    }
}

#[test]
fn iff_declared_form_end_must_exist_and_contain_the_body_payload() {
    let valid = ordinary();
    // All image bytes still exist, but the container is truncated or BODY escapes it.
    for declared in [(valid.len() - 8 + 2) as u32, (valid.len() - 8 - PLANAR.len()) as u32, 3, u32::MAX] {
        let mut bytes = valid.clone();
        bytes[4..8].copy_from_slice(&declared.to_be_bytes());
        assert!(matches!(decode(&bytes), Err(CodecError::Malformed { .. })), "FORM size {declared}");
    }
}

#[test]
fn iff_malformed_chunks_after_body_are_not_silently_ignored() {
    for suffix in [&b"JUN"[..], &b"JUNK\0\0\0\x04\x01\x02"[..], &b"JUNK\0\0\0\x01\x01"[..]] {
        let mut bytes = ordinary();
        bytes.extend_from_slice(suffix);
        set_form_size(&mut bytes);
        assert!(matches!(decode(&bytes), Err(CodecError::Malformed { .. })));
    }
}

#[test]
fn iff_chunk_padding_must_be_zero_and_inside_the_form() {
    let mut bytes = ordinary();
    append_chunk(&mut bytes, b"ANNO", b"x");
    set_form_size(&mut bytes);
    assert_eq!(decode(&bytes).unwrap().data(), PALETTE);
    *bytes.last_mut().unwrap() = 1;
    assert!(matches!(decode(&bytes), Err(CodecError::Malformed { .. })));
    // A physical padding byte is present, but declared outside FORM.
    *bytes.last_mut().unwrap() = 0;
    let declared = (bytes.len() - 9) as u32;
    bytes[4..8].copy_from_slice(&declared.to_be_bytes());
    assert!(matches!(decode(&bytes), Err(CodecError::Malformed { .. })));
}

#[test]
fn iff_last_header_and_palette_before_body_apply() {
    let replacement = [23, 29, 37, 41, 43, 53];
    let bytes = form(b"ILBM", &[(b"BMHD", &header(1, 1)), (b"CMAP", PALETTE), (b"BMHD", &header(2, 1)), (b"CMAP", &replacement), (b"BODY", PLANAR)]);
    let image = decode(&bytes).unwrap();
    assert_eq!(image.dimensions(), (2, 1));
    assert_eq!(image.data(), replacement);
    // An explicitly empty replacement CMAP restores the reader's default palette.
    let bytes = form(b"ILBM", &[(b"BMHD", &header(2, 1)), (b"CMAP", PALETTE), (b"CMAP", &[]), (b"BODY", PLANAR)]);
    assert_eq!(decode(&bytes).unwrap().data(), [0, 0, 0, 255, 255, 255]);
}

#[test]
fn iff_last_camg_before_body_controls_pixel_interpretation() {
    let ham = 0x800u32.to_be_bytes();
    let indexed = 0u32.to_be_bytes();
    let bytes = form(b"ILBM", &[(b"BMHD", &header(2, 1)), (b"CMAP", PALETTE), (b"CAMG", &ham), (b"CAMG", &indexed), (b"BODY", PLANAR)]);
    assert_eq!(decode(&bytes).unwrap().data(), PALETTE);
    let bytes = form(b"ILBM", &[(b"BMHD", &header(2, 1)), (b"CMAP", PALETTE), (b"CAMG", &indexed), (b"CAMG", &ham), (b"BODY", PLANAR)]);
    assert!(matches!(decode(&bytes), Err(CodecError::Unsupported { .. })));
}

#[test]
fn iff_properties_after_body_do_not_apply_retroactively() {
    let bytes =
        form(b"ILBM", &[(b"BMHD", &header(2, 1)), (b"CMAP", PALETTE), (b"BODY", PLANAR), (b"CAMG", &0x800u32.to_be_bytes()), (b"CMAP", &[0; 6])]);
    assert_eq!(decode(&bytes).unwrap().data(), PALETTE);
    let bytes = form(b"ILBM", &[(b"CMAP", PALETTE), (b"BODY", PLANAR), (b"BMHD", &header(2, 1))]);
    assert!(matches!(decode(&bytes), Err(CodecError::Malformed { .. })));
}

#[test]
fn iff_multiple_body_chunks_are_malformed() {
    let bytes = form(b"ILBM", &[(b"BMHD", &header(2, 1)), (b"CMAP", PALETTE), (b"BODY", PLANAR), (b"BODY", PLANAR)]);
    assert!(matches!(decode(&bytes), Err(CodecError::Malformed { .. })));
}

#[test]
fn iff_unknown_padded_chunks_and_data_outside_form_preserve_pixels() {
    // Exercise both stored layouts and deep RGB while checking unknown odd-size chunks.
    let deep = [0x40, 0].repeat(24); // black, white
    for (kind, planes, body, expected) in
        [(b"ILBM", 1, PLANAR, PALETTE), (b"PBM ", 8, &[0, 1][..], PALETTE), (b"ILBM", 24, &deep, &[0, 0, 0, 255, 255, 255][..])]
    {
        let mut bytes = form(kind, &[(b"ANNO", b"one"), (b"BMHD", &header(2, planes)), (b"CMAP", PALETTE), (b"BODY", body), (b"JUNK", b"x")]);
        // A trailing CAMG outside FORM must not be consumed by this image.
        append_chunk(&mut bytes, b"CAMG", &0x800u32.to_be_bytes());
        let image = decode(&bytes).unwrap();
        assert_eq!(image.dimensions(), (2, 1));
        assert_eq!(image.data(), expected);
    }
}
