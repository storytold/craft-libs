//! A small JPEG whose sampling factors and scans the test chooses, for tests of readers with frames that encoders seldom
//! write.

/// A baseline JPEG of 8 x 8 pixels with three components whose samples are all 128.
///
/// `factors` has the sampling factors of each component as the frame header holds them, with the horizontal one in the
/// upper four bits. `scans` has a list for each scan with the numbers of its components, which are 1 to 3. A list with
/// several components is one interleaved scan. The function panics on another component number, and does not check the
/// factors and the scans otherwise.
///
/// The JPEG decoder zune-jpeg 0.5.15 reads `gray([0x22, 0x11, 0x11], &[&[1, 2, 3]])`. It panics on
/// `gray([0x11, 0x22, 0x11], &[&[1], &[2], &[3]])`, where the first component has fewer samples than the second.
pub fn gray(factors: [u8; 3], scans: &[&[u8]]) -> Vec<u8> {
    let segment = |marker: u8, body: &[u8]| [&[0xFF, marker][..], &(body.len() as u16 + 2).to_be_bytes(), body].concat();
    // The only code of each Huffman table is one zero bit, for the symbol 0. It stands for a difference of zero from the
    // DC coefficient before it, and for the end of a block.
    let huffman = |class: u8| segment(0xC4, &[&[class << 4, 1][..], &[0; 16]].concat());
    let [first, second, third] = factors;
    let mut file = [
        vec![0xFF, 0xD8],
        segment(0xDB, &[&[0][..], &[1; 64]].concat()),
        segment(0xC0, &[8, 0, 8, 0, 8, 3, 1, first, 0, 2, second, 0, 3, third, 0]),
        huffman(0),
        huffman(1),
    ]
    .concat();
    for scan in scans {
        let mut header = vec![scan.len() as u8];
        header.extend(scan.iter().flat_map(|&component| [component, 0]));
        header.extend([0, 63, 0]);
        file.extend(segment(0xDA, &header));
        // The image is one unit of the scan. A scan of one component has one block in it, and an interleaved scan as many
        // of each component as its sampling factors say. Each block has two zero bits, and ones fill the last byte.
        let blocks_of = |&component: &u8| {
            let factors = factors[usize::from(component) - 1];
            usize::from(factors >> 4) * usize::from(factors & 15)
        };
        let blocks = if let [component] = scan { blocks_of(component).min(1) } else { scan.iter().map(blocks_of).sum() };
        let bits = 2 * blocks;
        file.extend(vec![0; bits / 8]);
        if bits % 8 > 0 {
            file.push(0xFF >> (bits % 8));
        }
    }
    file.extend([0xFF, 0xD9]);
    file
}

#[cfg(test)]
mod tests {
    use super::gray;

    /// The markers of the file, each with what its segment holds after the length. The data of a scan follows its header
    /// with a marker of 0.
    fn segments(file: &[u8]) -> Vec<(u8, &[u8])> {
        let mut rest = file.strip_prefix(&[0xFF, 0xD8]).unwrap();
        let mut found = Vec::new();
        while let &[0xFF, marker, high, low, ..] = rest {
            let (segment, after) = rest.split_at(2 + usize::from(u16::from_be_bytes([high, low])));
            found.push((marker, &segment[4..]));
            // No byte of a scan is 0xFF.
            let (bits, next) = after.split_at(after.iter().position(|&byte| byte == 0xFF).unwrap());
            if marker == 0xDA {
                found.push((0, bits));
            }
            rest = next;
        }
        assert_eq!(rest, [0xFF, 0xD9]);
        found
    }

    #[test]
    fn the_frame_and_the_scans_are_the_ones_asked_for() {
        let file = gray([0x11, 0x22, 0x41], &[&[2], &[1, 3]]);
        let segments = segments(&file);
        let of = |wanted: u8| segments.iter().filter(move |(marker, _)| *marker == wanted).map(|(_, body)| *body).collect::<Vec<_>>();
        assert_eq!(of(0xC0), [[8, 0, 8, 0, 8, 3, 1, 0x11, 0, 2, 0x22, 0, 3, 0x41, 0]]);
        assert_eq!(of(0xDA), [&[1, 2, 0, 0, 63, 0][..], &[2, 1, 0, 3, 0, 0, 63, 0]]);
        assert_eq!(of(0xC4).iter().map(|table| table[0]).collect::<Vec<_>>(), [0x00, 0x10]);
        // One block of the second component, then one of the first and four of the third.
        assert_eq!(of(0), [&[0b0011_1111][..], &[0, 0b0011_1111]]);
        assert_eq!(segments.len(), 8);
    }
}
