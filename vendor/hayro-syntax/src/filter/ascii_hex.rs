// Keep in sync with `hayro-postscript/src/string/ascii_hex.rs`.

use crate::trivia::is_white_space_character;
use crate::util::ByteBuf;

pub(crate) fn decode_into_controlled<B: ByteBuf>(data: &[u8], control: Option<&crate::cancel::Control>) -> Option<B> {
    decode_into_noting_cut(data, control, &mut false)
}

pub(crate) fn decode_into_noting_cut<B: ByteBuf>(
    data: &[u8],
    control: Option<&crate::cancel::Control>,
    cut: &mut bool,
) -> Option<B> {
    let mut checks = crate::cancel::Checkpoints::new(control);
    // Find end (at `>` or end of data) and check for whitespace.
    let mut has_whitespace = false;
    let mut end = data.len();

    for (idx, byte) in data.iter().enumerate() {
        checks.at(idx)?;
        has_whitespace |= is_white_space_character(*byte);

        if *byte == b'>' {
            end = idx;
            break;
        }
    }

    // Craft patch (cut images): an explicit end clears the cut and allows padding the last digit.
    let complete = end < data.len();
    let pad = complete || !*cut;
    let data = &data[..end];
    let mut decoded = B::with_capacity(data.len().div_ceil(2));

    if !has_whitespace {
        // Fast path, don't need to worry about white spaces.
        let (chunks, remainder) = data.as_chunks::<2>();

        let mut checks = crate::cancel::Checkpoints::new(control);
        for (i, &[hi, lo]) in chunks.iter().enumerate() {
            checks.at(i * 2)?;
            decoded.push(decode_hex_digit(hi)? << 4 | decode_hex_digit(lo)?);
        }

        if let [hi] = remainder {
            let hi = decode_hex_digit(*hi)?;
            if pad {
                decoded.push(hi << 4);
            }
        }
    } else {
        // Slow path, need to strip white spaces.
        let mut iter = data.iter().copied().enumerate();
        let mut checks = crate::cancel::Checkpoints::new(control);
        let mut read_byte = || -> Option<u8> {
            loop {
                let (i, b) = iter.next()?;
                checks.at(i)?;
                if !is_white_space_character(b) {
                    return Some(b);
                }
            }
        };

        loop {
            match (read_byte(), read_byte()) {
                (Some(hi), Some(lo)) => {
                    decoded.push(decode_hex_digit(hi)? << 4 | decode_hex_digit(lo)?);
                }
                (Some(hi), None) => {
                    let hi = decode_hex_digit(hi)?;
                    if pad {
                        decoded.push(hi << 4);
                    }

                    break;
                }
                (None, _) => break,
            }
        }
    }

    crate::cancel::check(control)?;
    *cut &= !complete;
    Some(decoded)
}

#[inline(always)]
pub(crate) fn decode_hex_digit(c: u8) -> Option<u8> {
    match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'A'..=b'F' => Some(c - b'A' + 10),
        b'a'..=b'f' => Some(c - b'a' + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::decode_into_controlled;
    use alloc::vec::Vec;

    fn decode(data: &[u8]) -> Option<Vec<u8>> {
        decode_into_controlled(data, None)
    }

    #[test]
    fn decode_simple() {
        let input = b"AF3E2901>";
        assert_eq!(decode(input).unwrap(), vec![0xaf, 0x3e, 0x29, 0x01]);
    }

    #[test]
    fn decode_whitespaces() {
        let input = b"AF3   E2   901>";
        assert_eq!(decode(input).unwrap(), vec![0xaf, 0x3e, 0x29, 0x01]);
    }

    #[test]
    // Not valid for ASCII hex streams since they require a trailing >,
    // but used by PDF hex strings as well.
    fn decode_without_gt() {
        let input = b"AF3E2901";
        assert_eq!(decode(input).unwrap(), vec![0xaf, 0x3e, 0x29, 0x01]);
    }

    #[test]
    fn decode_with_padding() {
        let input = b"AF3E291>";
        assert_eq!(decode(input).unwrap(), vec![0xaf, 0x3e, 0x29, 0x10]);
        // Craft patch (cut images): an uncut input can still be padded without an end marker.
        assert_eq!(decode(b"AF3E291").unwrap(), vec![0xaf, 0x3e, 0x29, 0x10]);
    }
}
