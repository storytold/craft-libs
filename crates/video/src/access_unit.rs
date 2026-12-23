//! The NAL units of the data one H.264 or HEVC `decode` call takes.

use craft_media::bitstream::{BitError, annexb_nals, length_prefixed_nal_units};

/// The NAL units of `data`: a sample of length-prefixed units when `length_size` is set (by an
/// `avcC` or `hvcC` record), else an Annex B byte stream.
///
/// A sample's framing is checked whole before any unit is returned, so a sample cut short is
/// refused before the decoder sees any of its units. Its units are then walked again, not listed:
/// a damaged sample of empty units would need a list many times its own size.
pub(crate) fn nal_units(data: &[u8], length_size: Option<usize>) -> Result<impl Iterator<Item = &[u8]>, BitError> {
    if let Some(size) = length_size {
        length_prefixed_nal_units(data, size).try_for_each(|unit| unit.map(drop))?;
    }
    Ok(leading_nal_units(data, length_size))
}

/// The NAL units of `data`, framed as [`nal_units`] takes it, up to one that is cut short.
pub(crate) fn leading_nal_units(data: &[u8], length_size: Option<usize>) -> impl Iterator<Item = &[u8]> {
    let (listed, walked) = match length_size {
        None => (annexb_nals(data), None),
        Some(size) => (Vec::new(), Some(length_prefixed_nal_units(data, size).map_while(Result::ok))),
    };
    // One iterator type for both framings: the side `data` is not in is empty.
    listed.into_iter().chain(walked.into_iter().flatten())
}

/// The NAL units of an Annex B `stream` as a sample of units behind 4-byte lengths.
#[cfg(test)]
pub(crate) fn length_prefixed(stream: &[u8]) -> Vec<u8> {
    let mut sample = Vec::new();
    for unit in annexb_nals(stream) {
        sample.extend_from_slice(&(unit.len() as u32).to_be_bytes());
        sample.extend_from_slice(unit);
    }
    sample
}
