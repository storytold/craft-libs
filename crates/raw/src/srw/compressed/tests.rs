use super::*;

// Hand-written fields, padded per row and emitted in little-endian words.
fn line(fields: &str, unit: usize) -> Vec<u8> {
    let mut stream = fields.replace(' ', "");
    stream.extend(std::iter::repeat_n('0', stream.len().next_multiple_of(unit * 8) - stream.len()));
    stream
        .as_bytes()
        .as_chunks::<32>()
        .0
        .iter()
        .flat_map(|word| u32::from_str_radix(std::str::from_utf8(word).unwrap(), 2).unwrap().to_le_bytes())
        .collect()
}

#[test]
fn v1_partial_block_vertical_prediction_and_transpose() {
    let mut src = vec![0; 16];
    src[12] = 128;
    let mut directory = Vec::new();
    for (direction, a, b) in [('0', "001", "010"), ('0', "011", "111"), ('1', "111", "001"), ('1', "001", "110")] {
        directory.extend((src.len() as u32).to_le_bytes());
        // Absolute widths of three, then the last pair of the block predicts
        // all sixteen elements of a zero-width block with only two visible.
        src.extend(line(&format!("{direction} 11111111 0011001100110011 {} {} 0 11111111 0000000000000000", a.repeat(8), b.repeat(8)), 8));
    }
    let mut out = [0; 18 * 4];
    v1(&src, &directory, 18, &mut out).unwrap();
    assert_eq!(out[..18], [129, 131].repeat(9));
    assert_eq!(out[18..36], [130, 127].repeat(9));
    assert_eq!(out[36..54], [130, 131].repeat(9));
    assert_eq!(out[54..], [131, 125].repeat(9));
    directory[4] = 8;
    assert!(v1(&src, &directory, 18, &mut out).is_err());
    directory[4] = 32;
    assert!(v1(&src[..src.len() - 8], &directory, 18, &mut out).is_err());
}

#[test]
fn huffman_is_continuous_across_rows_and_predicts_by_colour() {
    // +2,+3,-1,+1 / +3,+2,0,0 / +1,-1,0,0
    let codes = "111110 111111 110110 110111 111111 111110 110100 110100 110111 110110 110100 110100";
    let src: Vec<_> = codes
        .replace(' ', "")
        .as_bytes()
        .as_chunks::<8>()
        .0
        .iter()
        .map(|s| u8::from_str_radix(std::str::from_utf8(s).unwrap(), 2).unwrap())
        .collect();
    let mut out = [0; 12];
    huffman(&src, 4, &mut out, true).unwrap();
    assert_eq!(out, [2, 3, 1, 4, 3, 2, 3, 2, 3, 2, 3, 2]);
    assert!(huffman(&src[..8], 4, &mut out, true).is_err());
    assert!(huffman(&[0xd7, 0xff, 0xff], 2, &mut [0; 2], true).is_err());
    let mut first = [0; 2];
    huffman(&src, 4, &mut first, false).unwrap();
    assert_eq!(first, [2, 3]);
    assert!(huffman(&src[..1], 4, &mut first, false).is_err());
}

#[test]
fn v3_signed_groups_motion_average_and_row_alignment() {
    let mut src = vec![0; 16];
    src[0] = 0x4b;
    src[1] = 0x6b;
    src[12] = 128;
    // Widths of two, then keep those widths. Green alternates 0 and
    // +1. The other plane has -1 on the first row, -2 on the second.
    for other in ["11", "10"] {
        let data = format!("0001000100010001 {}", other.repeat(8));
        src.extend(line(&format!("1 11111111 0010001000100010 {data} 1 00000000 {data}"), 16));
    }
    // Mode 4 averages rightward, mode 2 leftward. All residuals zero.
    src.extend(line("0100 11111111 0000000000000000 0010 00000000", 16));
    let mut out = [0; 96];
    v3(&src, 32, &mut out).unwrap();
    assert_eq!(out[..4], [128, 127, 129, 127]);
    assert_eq!(out[32..36], [126, 128, 126, 129]);
    assert_eq!(out[64..68], [129, 127, 129, 127]);
    assert_eq!(out[80..84], [129, 127, 130, 126]);
    assert!(v3(&src[..src.len() - 16], 32, &mut out).is_err());
    let last = src.len() - 16;
    src[last..].copy_from_slice(&line("0000 11111111 0000000000000000 1 00000000", 16));
    assert!(v3(&src, 32, &mut out).is_err());
}

#[test]
fn v3_normal_quantization_and_skipped_block() {
    let mut src = vec![0; 16];
    src[0] = 0x45;
    src[1] = 0x6b;
    src[12] = 128;
    src.extend(line("11 000000000001 1 0 11111111 0010001000100010 0101010101010101 1111111111111111 1 1", 16));
    let mut out = [0; 32];
    v3(&src, 32, &mut out).unwrap();
    assert_eq!(out[..16], [132, 126].repeat(8));
    assert_eq!(out[16..], [133, 127].repeat(8));
    *src.last_mut().unwrap() = 1;
    assert!(v3(&src, 32, &mut out).is_err());
}
