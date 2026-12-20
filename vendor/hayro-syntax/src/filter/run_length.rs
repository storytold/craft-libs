use crate::reader::Reader;
use alloc::vec;
use alloc::vec::Vec;

/// PdfCraft patch: `limit` is the most bytes produced (see `filter::decode_limit`); a run of 128
/// copies costs two input bytes, so a few megabytes could ask for gigabytes.
pub(crate) fn decode(data: &[u8], limit: usize) -> Option<Vec<u8>> {
    decode_controlled(data, limit, None)
}

pub(crate) fn decode_controlled(data: &[u8], limit: usize, control: Option<&crate::cancel::Control>) -> Option<Vec<u8>> {
    decode_with_completion(data, limit, control).map(|(data, _)| data)
}

/// Craft patch (inspect): [`decode_controlled`], and whether the data reached its end-of-data byte.
pub(crate) fn decode_with_completion(
    data: &[u8],
    limit: usize,
    control: Option<&crate::cancel::Control>,
) -> Option<(Vec<u8>, bool)> {
    let mut reader = Reader::new(data);
    reader.set_control(control.cloned());
    let mut decoded = vec![];
    let mut checks = crate::cancel::Checkpoints::new(control);
    let mut complete = false;

    loop {
        checks.at(decoded.len())?;
        let left = limit.saturating_sub(decoded.len());
        if left == 0 {
            break;
        }
        let length = reader.read_byte()?;

        match length {
            128 => {
                complete = true;
                break;
            }
            0..=127 => {
                // PDFBOX-3990, just abort early if stream is invalid.
                let Some(bytes) = reader.read_bytes(length as usize + 1) else {
                    break;
                };

                decoded.extend(bytes.iter().take(left));
            }
            _ => {
                let length = (257 - length as usize).min(left);
                let byte = reader.read_byte()?;
                decoded.extend(core::iter::repeat_n(byte, length));
            }
        }
    }

    // PdfCraft patch: output cut at the limit is reported, never dropped silently.
    if decoded.len() >= limit {
        warn!("run-length stream stopped at its decode limit of {limit} bytes");
    }
    Some((decoded, complete))
}

#[cfg(test)]
mod tests {
    use crate::filter::run_length::decode;

    #[test]
    fn run_length() {
        let input = vec![4, 10, 11, 12, 13, 14, 253, 3, 128];
        assert_eq!(
            decode(&input, usize::MAX).unwrap(),
            vec![10, 11, 12, 13, 14, 3, 3, 3, 3]
        );
    }
}
