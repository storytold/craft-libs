use craft_tga::{Layout, Limits, decode};

// Truevision TGA 2.0 specification:
// Extension Area, field 24, byte offset 494.
// Type 3 = ordinary alpha; type 4 = premultiplied alpha.
//
// All sample values are synthetic. Alpha values 85 and 170
// represent exactly 1/3 and 2/3 opacity.

fn fixture(rle: bool, attribute_type: Option<u8>, pixels: &[[u8; 4]]) -> Vec<u8> {
    let mut file = vec![0u8; 18];

    file[2] = if rle { 10 } else { 2 };

    file[12..14].copy_from_slice(&(pixels.len() as u16).to_le_bytes());

    file[14..16].copy_from_slice(&1u16.to_le_bytes());

    file[16] = 32;
    file[17] = 0x28;

    if rle {
        // One valid raw packet, within a single scan line.
        file.push((pixels.len() - 1) as u8);
    }

    for &[r, g, b, a] in pixels {
        file.extend_from_slice(&[b, g, r, a]);
    }

    if let Some(attribute_type) = attribute_type {
        let offset = file.len() as u32;

        let mut extension = [0u8; 495];

        extension[..2].copy_from_slice(&495u16.to_le_bytes());

        extension[494] = attribute_type;

        file.extend_from_slice(&extension);
        file.extend_from_slice(&offset.to_le_bytes());
        file.extend_from_slice(&0u32.to_le_bytes());
        file.extend_from_slice(b"TRUEVISION-XFILE.\0");
    }

    file
}

const STORED: [[u8; 4]; 4] = [[85, 30, 10, 85], [170, 60, 20, 170], [17, 91, 233, 255], [0, 0, 0, 0]];

const STRAIGHT: [[u8; 4]; 4] = [[255, 90, 30, 85], [255, 90, 30, 170], [17, 91, 233, 255], [0, 0, 0, 0]];

fn assert_picture(file: &[u8], expected: &[[u8; 4]]) {
    let picture = decode(file, &Limits::default()).unwrap();

    assert_eq!(picture.width, expected.len() as u32);
    assert_eq!(picture.height, 1);
    assert_eq!(picture.layout, Layout::Rgba);
    assert!(picture.has_alpha);

    assert_eq!(picture.rgba, expected.concat(), "decoded pixels do not match straight-alpha RGBA");
}

#[test]
fn ordinary_alpha_extension_preserves_stored_colours() {
    for rle in [false, true] {
        assert_picture(&fixture(rle, Some(3), &STORED), &STORED);
    }
}

#[test]
fn footerless_alpha_preserves_stored_colours() {
    for rle in [false, true] {
        assert_picture(&fixture(rle, None, &STORED), &STORED);
    }
}

#[test]
fn uncompressed_premultiplied_alpha_decodes_to_straight_rgba() {
    assert_picture(&fixture(false, Some(4), &STORED), &STRAIGHT);
}

#[test]
fn rle_premultiplied_alpha_decodes_to_straight_rgba() {
    assert_picture(&fixture(true, Some(4), &STORED), &STRAIGHT);
}

#[test]
fn premultiplied_channels_round_and_clamp() {
    let stored = [[1, 2, 127, 128], [200, 0, 1, 100], [4, 5, 6, 0], [12, 34, 56, 255]];
    let expected = [[2, 4, 253, 128], [255, 0, 3, 100], [0, 0, 0, 0], [12, 34, 56, 255]];

    assert_picture(&fixture(false, Some(4), &stored), &expected);
}

#[test]
fn explicit_premultiplied_alpha_keeps_transparent_pixels() {
    let stored = [[0, 0, 0, 0]; 2];
    let mut file = fixture(false, Some(4), &stored);

    file[17] = 0x20;

    assert_picture(&file, &stored);
}

#[test]
fn other_attribute_types_preserve_existing_colours() {
    for attribute in [0, 1, 2, 3, 5, 255] {
        assert_picture(&fixture(false, Some(attribute), &STORED), &STORED);
    }
}

fn append_type4_extension(file: &mut Vec<u8>) {
    let offset = file.len() as u32;
    let mut extension = [0u8; 495];

    extension[..2].copy_from_slice(&495u16.to_le_bytes());
    extension[494] = 4;

    file.extend_from_slice(&extension);
    file.extend_from_slice(&offset.to_le_bytes());
    file.extend_from_slice(&0u32.to_le_bytes());
    file.extend_from_slice(b"TRUEVISION-XFILE.\0");
}

#[test]
fn grayscale_alpha_decodes_to_straight_rgba() {
    for rle in [false, true] {
        let mut file = vec![0u8; 18];

        file[2] = if rle { 11 } else { 3 };
        file[12] = 2;
        file[14] = 1;
        file[16] = 16;
        file[17] = 0x28;

        if rle {
            file.push(1);
        }

        file.extend_from_slice(&[30, 85, 60, 170]);
        append_type4_extension(&mut file);

        let picture = decode(&file, &Limits::default()).unwrap();

        assert_eq!(picture.layout, Layout::GrayAlpha);
        assert!(picture.has_alpha);
        assert_eq!(picture.rgba, [90, 90, 90, 85, 90, 90, 90, 170]);
    }
}

#[test]
fn colour_mapped_alpha_decodes_to_straight_rgba() {
    for rle in [false, true] {
        let mut file = vec![0u8; 18];

        file[1] = 1;
        file[2] = if rle { 9 } else { 1 };
        file[5] = 2;
        file[7] = 32;
        file[12] = 2;
        file[14] = 1;
        file[16] = 8;
        file[17] = 0x20;

        file.extend_from_slice(&[10, 30, 85, 85, 20, 60, 170, 170]);

        if rle {
            file.push(1);
        }

        file.extend_from_slice(&[0, 1]);
        append_type4_extension(&mut file);

        assert_picture(&file, &STRAIGHT[..2]);
    }
}

#[test]
fn incomplete_extension_does_not_enable_conversion() {
    let extension = 18 + STORED.len() * 4;

    let mut short = fixture(false, Some(4), &STORED);

    short[extension..extension + 2].copy_from_slice(&494u16.to_le_bytes());

    assert_picture(&short, &STORED);

    let mut truncated = fixture(false, Some(4), &STORED);
    truncated.remove(extension + 494);

    assert_picture(&truncated, &STORED);
}

#[test]
fn developer_directory_is_not_an_extension_attribute() {
    let extension = 18 + STORED.len() * 4;
    let mut file = fixture(false, Some(4), &STORED);

    file.truncate(extension + 494);

    let directory = file.len() as u32;

    file.extend_from_slice(&4u16.to_le_bytes());
    file.extend_from_slice(&[0; 40]);

    file.extend_from_slice(&(extension as u32).to_le_bytes());
    file.extend_from_slice(&directory.to_le_bytes());
    file.extend_from_slice(b"TRUEVISION-XFILE.\0");

    assert_picture(&file, &STORED);
}

#[test]
fn developer_payload_is_not_an_extension_attribute() {
    let extension = 18 + STORED.len() * 4;
    let mut file = fixture(false, Some(4), &STORED);

    file.truncate(extension + 494);

    let payload = file.len() as u32;
    file.push(4);

    let directory = file.len() as u32;

    file.extend_from_slice(&1u16.to_le_bytes());
    file.extend_from_slice(&1u16.to_le_bytes());
    file.extend_from_slice(&payload.to_le_bytes());
    file.extend_from_slice(&1u32.to_le_bytes());

    file.extend_from_slice(&(extension as u32).to_le_bytes());
    file.extend_from_slice(&directory.to_le_bytes());
    file.extend_from_slice(b"TRUEVISION-XFILE.\0");

    assert_picture(&file, &STORED);
}

#[test]
fn overlapping_table_is_not_an_extension_attribute() {
    let extension = 18 + STORED.len() * 4;
    let mut file = fixture(false, Some(4), &STORED);

    let table = (extension + 494) as u32;

    file[extension + 486..extension + 490].copy_from_slice(&table.to_le_bytes());

    assert_picture(&file, &STORED);
}

#[test]
fn shared_developer_payload_is_not_an_extension_attribute() {
    let extension = 18 + STORED.len() * 4;
    let mut file = fixture(false, Some(4), &STORED);

    file.truncate(file.len() - 26);

    let directory = file.len() as u32;

    // The developer entry and extension reference the same bytes.
    // Optional ambiguous metadata must not change valid pixels.
    file.extend_from_slice(&1u16.to_le_bytes());
    file.extend_from_slice(&1u16.to_le_bytes());
    file.extend_from_slice(&(extension as u32).to_le_bytes());
    file.extend_from_slice(&495u32.to_le_bytes());

    file.extend_from_slice(&(extension as u32).to_le_bytes());
    file.extend_from_slice(&directory.to_le_bytes());
    file.extend_from_slice(b"TRUEVISION-XFILE.\0");

    assert_picture(&file, &STORED);
}

#[test]
fn repeated_premultiplied_pixels_decode_to_straight_rgba() {
    let stored = [STORED[0]; 2];

    let mut file = fixture(true, Some(4), &stored);

    // Replace the two-pixel raw packet with a repeat packet.
    file.splice(18..27, [0x81, 10, 30, 85, 85]);

    // The shorter packet moves the extension four bytes earlier.
    let extension = 23u32;
    let footer = file.len() - 26;

    file[footer..footer + 4].copy_from_slice(&extension.to_le_bytes());

    assert_picture(&file, &[STRAIGHT[0]; 2]);
}

// Developer metadata may precede the extension. A valid
// adjacent range must not suppress premultiplied conversion,
// but an overlapping range makes the declaration ambiguous.

fn append_metadata_footer(file: &mut Vec<u8>, extension: usize, directory: usize) {
    file.extend_from_slice(&(extension as u32).to_le_bytes());
    file.extend_from_slice(&(directory as u32).to_le_bytes());
    file.extend_from_slice(b"TRUEVISION-XFILE.\0");
}

fn type4_record() -> [u8; 495] {
    let mut extension = [0u8; 495];

    extension[..2].copy_from_slice(&495u16.to_le_bytes());
    extension[494] = 4;

    extension
}

fn preceding_payload_fixture(rle: bool, overlap: bool) -> Vec<u8> {
    let mut file = fixture(rle, None, &STORED);

    let payload = file.len();

    file.extend_from_slice(&[11, 22, 33]);

    let extension = file.len();

    file.extend_from_slice(&type4_record());

    let directory = file.len();

    file.extend_from_slice(&1u16.to_le_bytes());
    file.extend_from_slice(&7u16.to_le_bytes());
    file.extend_from_slice(&(payload as u32).to_le_bytes());

    let length = if overlap { 4u32 } else { 3u32 };

    file.extend_from_slice(&length.to_le_bytes());

    append_metadata_footer(&mut file, extension, directory);

    file
}

fn preceding_directory_fixture(rle: bool, overlap: bool) -> Vec<u8> {
    let mut file = fixture(rle, None, &STORED);

    let directory = file.len();

    // A one-entry developer directory occupies 12 bytes.
    // In the malformed case the extension starts within it.
    let extension = directory + if overlap { 2 } else { 12 };

    file.resize(extension, 0);
    file.extend_from_slice(&type4_record());

    let payload = file.len();

    file.push(42);

    file[directory..directory + 2].copy_from_slice(&1u16.to_le_bytes());

    if !overlap {
        file[directory + 2..directory + 4].copy_from_slice(&7u16.to_le_bytes());
    }

    file[directory + 4..directory + 8].copy_from_slice(&(payload as u32).to_le_bytes());

    file[directory + 8..directory + 12].copy_from_slice(&1u32.to_le_bytes());

    append_metadata_footer(&mut file, extension, directory);

    file
}

#[test]
fn preceding_overlapping_payload_does_not_enable_conversion() {
    for rle in [false, true] {
        assert_picture(&preceding_payload_fixture(rle, true), &STORED);
    }
}

#[test]
fn preceding_adjacent_payload_preserves_conversion() {
    for rle in [false, true] {
        assert_picture(&preceding_payload_fixture(rle, false), &STRAIGHT);
    }
}

#[test]
fn preceding_overlapping_directory_does_not_enable_conversion() {
    for rle in [false, true] {
        assert_picture(&preceding_directory_fixture(rle, true), &STORED);
    }
}

#[test]
fn preceding_adjacent_directory_preserves_conversion() {
    for rle in [false, true] {
        assert_picture(&preceding_directory_fixture(rle, false), &STRAIGHT);
    }
}

// Truevision TGA 2.0, extension fields 21–27.
// Test declared table extents, rather than only their start offsets.
// The decoder need not interpret the optional table contents.

fn preceding_referenced_table(rle: bool, field: usize, overlap: bool) -> Vec<u8> {
    let mut file = fixture(rle, None, &STORED);
    let table = file.len();

    let length = match field {
        482 => 2048,
        486 => 2 + 2 * 2 * 4,
        490 => usize::from(u16::from_le_bytes([file[14], file[15]])) * 4,
        _ => unreachable!(),
    };

    let extension = table + length - usize::from(overlap);

    file.resize(extension, 0);

    if field == 486 {
        // Uncompressed 2 × 2 BGRA32 postage stamp.
        file[table] = 2;
        file[table + 1] = 2;
    }

    let mut record = type4_record();

    record[field..field + 4].copy_from_slice(&(table as u32).to_le_bytes());

    file.extend_from_slice(&record);

    append_metadata_footer(&mut file, extension, 0);

    file
}

#[test]
fn preceding_colour_correction_overlap_preserves_stored_colours() {
    for rle in [false, true] {
        assert_picture(&preceding_referenced_table(rle, 482, true), &STORED);
    }
}

#[test]
fn preceding_colour_correction_adjacency_preserves_conversion() {
    for rle in [false, true] {
        assert_picture(&preceding_referenced_table(rle, 482, false), &STRAIGHT);
    }
}

#[test]
fn preceding_postage_stamp_overlap_preserves_stored_colours() {
    for rle in [false, true] {
        assert_picture(&preceding_referenced_table(rle, 486, true), &STORED);
    }
}

#[test]
fn preceding_postage_stamp_adjacency_preserves_conversion() {
    for rle in [false, true] {
        assert_picture(&preceding_referenced_table(rle, 486, false), &STRAIGHT);
    }
}

#[test]
fn preceding_scan_line_table_overlap_preserves_stored_colours() {
    for rle in [false, true] {
        assert_picture(&preceding_referenced_table(rle, 490, true), &STORED);
    }
}

#[test]
fn preceding_scan_line_table_adjacency_preserves_conversion() {
    for rle in [false, true] {
        assert_picture(&preceding_referenced_table(rle, 490, false), &STRAIGHT);
    }
}

// The postage stamp stores image samples, not decoded
// RGBA pixels or expanded colour-map entries.
#[test]
fn preceding_postage_stamp_uses_stored_index_width() {
    for depth in [8u8, 16] {
        for rle in [false, true] {
            for overlap in [false, true] {
                let mut file = vec![0u8; 18];

                file[1] = 1;
                file[2] = if rle { 9 } else { 1 };
                file[5] = 2;
                file[7] = 32;
                file[12] = 2;
                file[14] = 1;
                file[16] = depth;
                file[17] = 0x20;

                file.extend_from_slice(&[10, 30, 85, 85, 20, 60, 170, 170]);

                if rle {
                    file.push(1);
                }

                if depth == 8 {
                    file.extend_from_slice(&[0, 1]);
                } else {
                    file.extend_from_slice(&[0, 0, 1, 0]);
                }

                let table = file.len();
                let sample_bytes = usize::from(depth) / 8;
                let length = 2 + 2 * 2 * sample_bytes;
                let extension = table + length - usize::from(overlap);

                file.resize(extension, 0);

                file[table] = 2;
                file[table + 1] = 2;

                let mut record = type4_record();

                record[486..490].copy_from_slice(&(table as u32).to_le_bytes());

                file.extend_from_slice(&record);

                append_metadata_footer(&mut file, extension, 0);

                let expected = if overlap { &STORED[..2] } else { &STRAIGHT[..2] };

                assert_picture(&file, expected);
            }
        }
    }
}

// Scan-line table size depends on image height, not width
// or the number of compressed packets.
#[test]
fn preceding_scan_line_table_uses_image_height() {
    for rle in [false, true] {
        for overlap in [false, true] {
            let mut file = fixture(false, None, &STORED);

            file[12..14].copy_from_slice(&1u16.to_le_bytes());
            file[14..16].copy_from_slice(&4u16.to_le_bytes());

            if rle {
                file[2] = 10;

                // Four raw packets, each holding one row.
                for at in [30, 26, 22, 18] {
                    file.insert(at, 0);
                }
            }

            let table = file.len();
            let extension = table + 16 - usize::from(overlap);

            file.resize(extension, 0);

            let mut record = type4_record();

            record[490..494].copy_from_slice(&(table as u32).to_le_bytes());

            file.extend_from_slice(&record);

            append_metadata_footer(&mut file, extension, 0);

            let picture = decode(&file, &Limits::default()).unwrap();

            assert_eq!((picture.width, picture.height), (1, 4));

            assert_eq!(picture.layout, Layout::Rgba);
            assert!(picture.has_alpha);

            let expected = if overlap { &STORED } else { &STRAIGHT };

            assert_eq!(picture.rgba, expected.concat());
        }
    }
}
