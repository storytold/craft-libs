use crate::reader::Reader;
use alloc::vec;
use alloc::vec::Vec;

/// PdfCraft patch: `limit` is the most bytes produced (see `filter::decode_limit`); a run of 128
/// copies costs two input bytes, so a few megabytes could ask for gigabytes.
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
    let mut reader = Reader::new(data);
    reader.set_control(control.cloned());
    let mut decoded = vec![];
    let mut checks = crate::cancel::Checkpoints::new(control);

    let output_cut = loop {
        checks.at(decoded.len())?;
        let left = limit.saturating_sub(decoded.len());
        if left == 0 {
            // Craft patch (cut images): check for either a run past the limit or an explicit end.
            break match reader.read_byte() {
                Some(length @ 0..=127) => reader.read_bytes(length as usize + 1).is_some(),
                Some(129..) => reader.read_byte().is_some(),
                Some(128) => {
                    *cut = false;
                    false
                }
                None => false,
            };
        }
        let length = reader.read_byte()?;

        match length {
            128 => {
                *cut = false;
                break false;
            }
            0..=127 => {
                // PDFBOX-3990, just abort early if stream is invalid.
                let Some(bytes) = reader.read_bytes(length as usize + 1) else {
                    break false;
                };

                decoded.extend(bytes.iter().take(left));
                if bytes.len() > left {
                    break true;
                }
            }
            _ => {
                let length = 257 - length as usize;
                let byte = reader.read_byte()?;
                decoded.extend(core::iter::repeat_n(byte, length.min(left)));
                if length > left {
                    break true;
                }
            }
        }
    };

    // PdfCraft patch: output cut at the limit is reported, never dropped silently.
    if output_cut {
        *cut = true;
        warn!("run-length stream stopped at its decode limit of {limit} bytes");
    }
    Some(decoded)
}

#[cfg(test)]
mod tests {
    use crate::filter::run_length::{decode, decode_controlled};

    /// Craft patch (cut images): output is cut only when the data holds more bytes than the limit.
    #[test]
    fn only_a_limit_that_leaves_bytes_out_cuts() {
        // Three literal bytes, then two copies of a byte.
        let input = [2, 10, 11, 12, 255, 3, 128];
        let cut = |limit| {
            let mut cut = false;
            let decoded = decode_controlled(&input, limit, None, &mut cut).unwrap();
            assert_eq!(decoded, [10, 11, 12, 3, 3][..limit.min(5)]);
            cut
        };
        for (limit, expected) in [(0, true), (2, true), (3, true), (4, true), (5, false), (6, false)] {
            assert_eq!(cut(limit), expected, "limit {limit}");
        }
        // Runs whose bytes are missing give nothing past the limit.
        for rest in [&[][..], &[1, 7], &[200]] {
            let input = [[0, 10].as_slice(), rest].concat();
            let mut cut = false;
            decode_controlled(&input, 1, None, &mut cut).unwrap();
            assert!(!cut, "{rest:?}");
        }
    }

    #[test]
    fn run_length() {
        let input = vec![4, 10, 11, 12, 13, 14, 253, 3, 128];
        assert_eq!(
            decode(&input, usize::MAX).unwrap(),
            vec![10, 11, 12, 13, 14, 3, 3, 3, 3]
        );
    }
}
