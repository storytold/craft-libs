// Keep in sync with `hayro-postscript/src/string/ascii_85.rs`.

use crate::reader::Reader;
use crate::trivia::is_white_space_character;
use alloc::vec::Vec;

/// PdfCraft patch: `limit` is the most bytes produced (see `filter::decode_limit`); each `z` costs
/// one input byte and yields four, so a Flate stream of them would outgrow the budget.
#[cfg(test)]
pub(crate) fn decode(data: &[u8], limit: usize) -> Option<Vec<u8>> {
    decode_controlled(data, limit, None, &mut false)
}

pub(crate) fn decode_controlled(
    data: &[u8],
    limit: usize,
    control: Option<&crate::cancel::Control>,
    cut: &mut bool,
) -> Option<Vec<u8>> {
    const POW_85: [u32; 5] = [52200625, 614125, 7225, 85, 1];

    let mut reader = Reader::new(data);
    reader.set_control(control.cloned());

    let mut read_byte = || -> Option<u8> {
        loop {
            let b = reader.read_byte()?;

            // White space characters should be ignored.
            if !is_white_space_character(b) {
                return Some(b);
            }
        }
    };

    let flush_group = |group: &mut Vec<u8>, decoded: &mut Vec<u8>| -> Option<()> {
        let (digits, output_len): ([u32; 5], usize) = match group.len() {
            0 => return Some(()),
            1 => return None, // A single character is not valid.
            2 => (
                [group[0], group[1], b'u', b'u', b'u'].map(|b| (b - b'!') as u32),
                1,
            ),
            3 => (
                [group[0], group[1], group[2], b'u', b'u'].map(|b| (b - b'!') as u32),
                2,
            ),
            4 => (
                [group[0], group[1], group[2], group[3], b'u'].map(|b| (b - b'!') as u32),
                3,
            ),
            5 => (
                [group[0], group[1], group[2], group[3], group[4]].map(|b| (b - b'!') as u32),
                4,
            ),
            _ => unreachable!(),
        };

        let value = digits[0]
            .checked_mul(POW_85[0])?
            .checked_add(digits[1].checked_mul(POW_85[1])?)?
            .checked_add(digits[2].checked_mul(POW_85[2])?)?
            .checked_add(digits[3].checked_mul(POW_85[3])?)?
            .checked_add(digits[4])?;

        decoded.extend_from_slice(&value.to_be_bytes()[..output_len]);
        group.clear();
        Some(())
    };

    let mut decoded = Vec::with_capacity((data.len() * 4 / 5).min(limit));
    let mut group = Vec::with_capacity(5);
    loop {
        let byte = read_byte();
        let end = match byte {
            Some(b @ b'!'..=b'u') => {
                group.push(b);
                if group.len() == 5 {
                    flush_group(&mut group, &mut decoded).map(|()| false)
                } else {
                    Some(false)
                }
            }
            Some(b'z') => flush_group(&mut group, &mut decoded).map(|()| {
                decoded.extend_from_slice(&[0, 0, 0, 0]);
                false
            }),
            // Accept a missing '>' or end marker (see PDFBOX-5910).
            Some(b'~') => flush_group(&mut group, &mut decoded).map(|()| true),
            None => {
                crate::cancel::check(control)?;
                flush_group(&mut group, &mut decoded).map(|()| true)
            }
            _ => None, // Invalid character.
        };
        // Craft patch (cut images): use ordinary group validation at the limit. Keep the prefix
        // when the first group beyond it is invalid.
        match end {
            Some(false) if decoded.len() <= limit => {}
            // Craft patch (cut images): an explicit end makes any missing suffix irrelevant.
            Some(true) if byte == Some(b'~') => {
                *cut = false;
                break;
            }
            None if decoded.len() < limit => return None,
            _ => break,
        }
    }
    if decoded.len() > limit {
        *cut = true;
        decoded.truncate(limit);
        warn!("ascii85 stream stopped at its decode limit of {limit} bytes");
    }
    Some(decoded)
}

#[cfg(test)]
mod tests {
    use super::{decode, decode_controlled};

    /// Craft patch (cut images): output is cut only when the data holds more bytes than the limit.
    #[test]
    fn only_a_limit_that_leaves_bytes_out_cuts() {
        for (data, limit, expected) in [
            (b"zz~>".as_slice(), 4, true),
            (b"zz~>", 7, true),
            (b"zz ~>", 8, false),
            (b"zz", 8, false),
            (b"z!!~>", 4, true),
            (b"z!~>", 4, false),
            (b"zuu~>", 4, false),
            (b"z!", 4, false),
            (b"!!!!~>", 2, true),
            (b"!!!!", 2, true),
            (b"!!!!~>", 3, false),
        ] {
            let mut cut = false;
            let decoded = decode_controlled(data, limit, None, &mut cut).unwrap();
            assert_eq!(cut, expected, "{data:?} at {limit}");
            assert_eq!(decoded.len(), limit);
        }
    }

    #[test]
    fn output_stops_at_the_limit() {
        assert_eq!(decode(&[b'z'; 100], 10).unwrap().len(), 10);
        assert_eq!(decode(b"zz~>", 100).unwrap(), [0; 8]);
        assert_eq!(decode(b"!!!!~>", 2).unwrap().len(), 2);
        assert_eq!(decode(b"!!!!", 2).unwrap().len(), 2);
    }
}
