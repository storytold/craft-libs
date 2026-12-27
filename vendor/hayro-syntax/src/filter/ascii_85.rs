// Keep in sync with `hayro-postscript/src/string/ascii_85.rs`.

use crate::reader::Reader;
use crate::trivia::is_white_space_character;
use alloc::vec::Vec;

/// PdfCraft patch: `limit` is the most bytes produced (see `filter::decode_limit`); each `z` costs
/// one input byte and yields four, so a Flate stream of them would outgrow the budget.
pub(crate) fn decode(data: &[u8], limit: usize) -> Option<Vec<u8>> {
    decode_controlled(data, limit, None)
}

pub(crate) fn decode_controlled(data: &[u8], limit: usize, control: Option<&crate::cancel::Control>) -> Option<Vec<u8>> {
    decode_with_completion(data, limit, control).map(|(data, _)| data)
}

/// Craft patch (inspect): [`decode_controlled`], and whether the data reached its `~>` end within
/// `limit`.
pub(crate) fn decode_with_completion(
    data: &[u8],
    limit: usize,
    control: Option<&crate::cancel::Control>,
) -> Option<(Vec<u8>, bool)> {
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
        if decoded.len() >= limit {
            decoded.truncate(limit);
            warn!("ascii85 stream stopped at its decode limit of {limit} bytes");

            return Some((decoded, false));
        }

        let Some(b) = read_byte() else {
            crate::cancel::check(control)?;
            // Be lenient and accept what we have (see PDFBOX-5910).
            flush_group(&mut group, &mut decoded)?;
            decoded.truncate(limit);

            return Some((decoded, false));
        };

        match b {
            b'!'..=b'u' => {
                group.push(b);

                if group.len() == 5 {
                    flush_group(&mut group, &mut decoded)?;
                }
            }
            b'z' => {
                flush_group(&mut group, &mut decoded)?;
                decoded.extend_from_slice(&[0, 0, 0, 0]);
            }
            b'~' => {
                // Technically requires a '>', but there is a PDF where it isn't
                // appended and decodes fine in other viewers.
                flush_group(&mut group, &mut decoded)?;
                let complete = read_byte() == Some(b'>') && decoded.len() < limit;
                decoded.truncate(limit);

                return Some((decoded, complete));
            }
            _ => return None, // Invalid character.
        }
    }
}

#[cfg(test)]
mod tests {
    use super::decode;

    #[test]
    fn output_stops_at_the_limit() {
        assert_eq!(decode(&[b'z'; 100], 10).unwrap().len(), 10);
        assert_eq!(decode(b"zz~>", 100).unwrap(), [0; 8]);
        assert_eq!(decode(b"!!!!~>", 2).unwrap().len(), 2);
        assert_eq!(decode(b"!!!!", 2).unwrap().len(), 2);
    }
}
