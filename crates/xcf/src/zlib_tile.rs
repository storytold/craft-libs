//! One zlib stream per tile (XCF "zlib compressed tile data", RFC 1950 §§2.2–2.3).
//! See ../clean-room/tile-decoding.md for sources and framing assumptions.

use crate::{Result, TILE, invalid};
use flate2::{Decompress, FlushDecompress, Status};

// The largest supported pixel is RGBA with four 64-bit samples.
const MAX_TILE_BYTES: usize = (TILE as usize) * (TILE as usize) * 4 * 8;

fn tile_buffer(length: usize) -> Result<Vec<u8>> {
    let mut samples = Vec::new();
    samples.try_reserve_exact(length).map_err(|_| invalid("not enough memory for a zlib tile"))?;
    samples.resize(length, 0);
    Ok(samples)
}

pub(crate) fn inflate(input: &[u8], expected: usize) -> Result<Vec<u8>> {
    if !(1..=MAX_TILE_BYTES).contains(&expected) {
        return Err(invalid("invalid zlib tile size"));
    }

    // Limit work even when empty deflate blocks produce no output. The last
    // tile's slice may include unrelated records, so bound only what we read.
    let limit = 64 * 1024 + 2 * expected;
    let capped = input.len() > limit;
    let input = input.get(..limit).unwrap_or(input);

    // One spare byte makes excess output observable even when the declared
    // size is exactly filled before the end of the stream.
    let mut samples = tile_buffer(expected + 1)?;
    let mut stream = Decompress::new(true);
    let status = stream.decompress(input, &mut samples, FlushDecompress::Finish).map_err(|cause| invalid(format!("damaged zlib tile: {cause}")))?;

    // StreamEnd verifies Adler-32. The last tile can be followed by other
    // records, so only the output length must match exactly.
    if stream.total_out() > expected as u64 {
        return Err(invalid("zlib tile exceeds its declared output size"));
    }
    if status != Status::StreamEnd {
        return Err(invalid(if capped { "zlib tile exceeds the compressed input limit" } else { "incomplete zlib tile stream" }));
    }
    if stream.total_out() < expected as u64 {
        return Err(invalid("zlib tile produced too few bytes"));
    }
    samples.truncate(expected);
    Ok(samples)
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::{Compression, write::ZlibEncoder};
    use std::io::Write;

    #[test]
    fn empty_blocks_count_against_the_input_budget_but_later_records_do_not() {
        let mut writer = ZlibEncoder::new(Vec::new(), Compression::fast());
        writer.write_all(&[41]).unwrap();
        let stream = writer.finish().unwrap();
        // RFC 1951 §§3.2.3–4: non-final stored block, LEN=0, NLEN=0xffff.
        let padding = [0, 0, 0, 0xff, 0xff].repeat(14_000);
        let mut padded = stream[..2].to_vec();
        padded.extend_from_slice(&padding);
        padded.extend_from_slice(&stream[2..]);
        let mut sample = [0; 2];
        let status = Decompress::new(true).decompress(&padded, &mut sample, FlushDecompress::Finish).unwrap();
        assert_eq!(status, Status::StreamEnd);
        assert_eq!(inflate(&padded, 1), Err(invalid("zlib tile exceeds the compressed input limit")));

        let mut followed = stream;
        followed.extend(padding);
        assert_eq!(inflate(&followed, 1).unwrap(), [41]);
    }

    #[test]
    fn missing_trailer_and_decoder_failure_have_distinct_diagnostics() {
        let mut writer = ZlibEncoder::new(Vec::new(), Compression::fast());
        writer.write_all(&[1, 2, 3]).unwrap();
        let mut bytes = writer.finish().unwrap();
        assert_eq!(inflate(&bytes[..bytes.len() - 1], 3), Err(invalid("incomplete zlib tile stream")));
        *bytes.last_mut().unwrap() ^= 1;
        let cause = Decompress::new(true).decompress(&bytes, &mut [0; 4], FlushDecompress::Finish).unwrap_err();
        assert_eq!(inflate(&bytes, 3), Err(invalid(format!("damaged zlib tile: {cause}"))));
    }

    #[test]
    fn impossible_tile_reservation_returns_an_error() {
        // A capacity overflow exercises the reservation error without exhausting RAM.
        assert!(tile_buffer(usize::MAX).is_err());
    }

    #[test]
    fn a_second_stream_cannot_supply_missing_samples() {
        let mut writer = ZlibEncoder::new(Vec::new(), Compression::fast());
        writer.write_all(&[4, 9, 16]).unwrap();
        let mut pair = writer.finish().unwrap();
        pair.extend_from_within(..);
        assert_eq!(inflate(&pair, 6), Err(invalid("zlib tile produced too few bytes")));
        assert_eq!(inflate(&pair, 3).unwrap(), [4, 9, 16]);
    }

    #[test]
    fn full_double_precision_rgba_tile_is_bounded_by_its_declared_size() {
        let samples = vec![0x37; 64 * 64 * 4 * 8];
        let mut writer = ZlibEncoder::new(Vec::new(), Compression::fast());
        writer.write_all(&samples).unwrap();
        let encoded = writer.finish().unwrap();
        assert_eq!(inflate(&encoded, samples.len()).unwrap(), samples);
        assert_eq!(inflate(&encoded, 1), Err(invalid("zlib tile exceeds its declared output size")));
        assert!(inflate(&encoded, usize::MAX).is_err());
    }
}
