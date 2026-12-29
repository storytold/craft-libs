use std::io::Cursor;
use std::io::prelude::*;

use jxl_bitstream::Bitstream;
use jxl_grid::{AllocHandle, AllocTracker};

use crate::{Error, Result};

// Craft patch (tracked ICC profile)
/// Records a buffer of `bytes` bytes, or returns an error if it exceeds the limit of `tracker`.
pub(crate) fn track(tracker: Option<&AllocTracker>, bytes: usize) -> Result<Option<AllocHandle>> {
    let handle = tracker
        .map(|tracker| tracker.alloc::<u8>(bytes))
        .transpose()?;
    Ok(handle)
}

// Craft patch (tracked ICC profile)
/// Returns an error if `len` more bytes would make the profile longer than its declared size.
fn check_room(out: &[u8], output_size: u64, len: usize) -> Result<()> {
    if len as u64 > output_size.saturating_sub(out.len() as u64) {
        return Err(Error::InvalidIccStream(
            "ICC command exceeds declared output size",
        ));
    }
    Ok(())
}

// Craft patch (ICC command bounds). Check the encoded length before narrowing it.
fn read_data_len(commands: &mut Cursor<&[u8]>, data: &[u8]) -> Result<usize> {
    let len = varint(commands)?;
    if len > data.len() as u64 {
        return Err(Error::InvalidIccStream("stream is too short"));
    }
    Ok(len as usize)
}

/// Reads the encoded ICC profile stream from the given bitstream.
pub fn read_icc(bitstream: &mut Bitstream) -> Result<Vec<u8>> {
    read_icc_with_tracker(bitstream, None).map(|(encoded_icc, _)| encoded_icc)
}

// Craft patch (tracked ICC profile)
/// Reads the encoded ICC profile stream from the given bitstream, recording the buffer in `tracker`.
///
/// The buffer counts against the limit until the returned handle is dropped.
pub fn read_icc_with_tracker(
    bitstream: &mut Bitstream,
    tracker: Option<&AllocTracker>,
) -> Result<(Vec<u8>, Option<AllocHandle>)> {
    let enc_size = bitstream.read_u64()?;
    tracing::trace!(enc_size);

    if enc_size > (1 << 28) {
        // Avoids allocating too much memory (>256MiB)
        // Maximum ICC output_size for Level 10
        return Err(
            jxl_bitstream::Error::ProfileConformance("Too large encoded ICC profile").into(),
        );
    }

    let mut decoder = jxl_coding::Decoder::parse(bitstream, 41)?;

    let max_size_header_len = enc_size.min(18) as usize;
    let mut encoded_icc = vec![0u8; max_size_header_len];
    let mut b1 = 0u8;
    let mut b2 = 0u8;
    decoder.begin(bitstream)?;
    for (idx, b) in encoded_icc.iter_mut().enumerate() {
        let sym = decoder.read_varint(bitstream, get_icc_ctx(idx, b1, b2))?;
        if sym >= 256 {
            return Err(Error::InvalidIccStream("decoded value out of range"));
        }
        *b = sym as u8;

        b2 = b1;
        b1 = *b;
    }

    let mut tmp_cursor = Cursor::new(&*encoded_icc);
    let output_size = varint(&mut tmp_cursor)?;
    let commands_size = varint(&mut tmp_cursor)?;
    let stream_offset = tmp_cursor.position();
    tracing::trace!(
        enc_size,
        output_size,
        commands_size,
        stream_offset,
        "Quick ICC validity check",
    );

    if stream_offset + commands_size > enc_size {
        return Err(Error::InvalidIccStream("invalid commands_size"));
    }

    if output_size > (1 << 28) {
        return Err(jxl_bitstream::Error::ProfileConformance("ICC output_size too large").into());
    }

    if output_size + 65536 < enc_size {
        return Err(Error::InvalidIccStream(
            "reported output_size is far smaller than enc_size",
        ));
    }

    // Read remaining data
    let handle = track(tracker, enc_size as usize)?;
    encoded_icc.reserve_exact(enc_size as usize - max_size_header_len);
    encoded_icc.resize(enc_size as usize, 0);
    for (idx, b) in encoded_icc.iter_mut().enumerate().skip(max_size_header_len) {
        let sym = decoder.read_varint(bitstream, get_icc_ctx(idx, b1, b2))?;
        if sym >= 256 {
            return Err(Error::InvalidIccStream("decoded value out of range"));
        }
        *b = sym as u8;

        b2 = b1;
        b1 = *b;
    }

    decoder.finalize()?;
    Ok((encoded_icc, handle))
}

fn get_icc_ctx(idx: usize, b1: u8, b2: u8) -> u32 {
    if idx <= 128 {
        return 0;
    }

    let p1 = match b1 {
        b'a'..=b'z' | b'A'..=b'Z' => 0,
        b'0'..=b'9' | b'.' | b',' => 1,
        0..=1 => 2 + b1 as u32,
        2..=15 => 4,
        241..=254 => 5,
        255 => 6,
        _ => 7,
    };
    let p2 = match b2 {
        b'a'..=b'z' | b'A'..=b'Z' => 0,
        b'0'..=b'9' | b'.' | b',' => 1,
        0..=15 => 2,
        241..=255 => 3,
        _ => 4,
    };

    1 + p1 + 8 * p2
}

fn varint(stream: &mut Cursor<&[u8]>) -> Result<u64> {
    let mut value = 0u64;
    let mut shift = 0;
    let mut b = 0;
    while shift < 63 {
        stream
            .read_exact(std::slice::from_mut(&mut b))
            .map_err(|_| Error::InvalidIccStream("stream is too short"))?;
        value |= ((b & 0x7f) as u64) << shift;
        if b & 0x80 == 0 {
            break;
        }
        shift += 7;
    }
    Ok(value)
}

fn predict_header(idx: usize, output_size: u32, header: &[u8]) -> u8 {
    match idx {
        0..=3 => output_size.to_be_bytes()[idx],
        8 => 4,
        12..=23 => b"mntrRGB XYZ "[idx - 12],
        36..=39 => b"acsp"[idx - 36],
        // APPL
        41 | 42 if header[40] == b'A' => b'P',
        43 if header[40] == b'A' => b'L',
        // MSFT
        41 if header[40] == b'M' => b'S',
        42 if header[40] == b'M' => b'F',
        43 if header[40] == b'M' => b'T',
        // SGI_
        42 if header[40] == b'S' && header[41] == b'G' => b'I',
        43 if header[40] == b'S' && header[41] == b'G' => b' ',
        // SUNW
        42 if header[40] == b'S' && header[41] == b'U' => b'N',
        43 if header[40] == b'S' && header[41] == b'U' => b'W',
        70 => 246,
        71 => 214,
        73 => 1,
        78 => 211,
        79 => 45,
        80..=83 => header[4 + idx - 80],
        _ => 0,
    }
}

fn shuffle2(bytes: &[u8]) -> Vec<u8> {
    let len = bytes.len();
    let mut out = Vec::with_capacity(bytes.len());
    let height = len / 2;
    let odd = len % 2;
    for idx in 0..height {
        out.push(bytes[idx]);
        out.push(bytes[idx + height + odd]);
    }
    if odd != 0 {
        out.push(bytes[height]);
    }
    out
}

fn shuffle4(bytes: &[u8]) -> Vec<u8> {
    let len = bytes.len();
    let mut out = Vec::with_capacity(bytes.len());
    let step = len / 4;
    let wide_count = len % 4;
    for idx in 0..step {
        let mut base = idx;
        for _ in 0..wide_count {
            out.push(bytes[base]);
            base += step + 1;
        }
        for _ in wide_count..4 {
            out.push(bytes[base]);
            base += step;
        }
    }
    for idx in 1..=wide_count {
        out.push(bytes[(step + 1) * idx - 1]);
    }
    out
}

/// Decodes the given ICC profile stream.
pub fn decode_icc(stream: &[u8]) -> Result<Vec<u8>> {
    decode_icc_with_tracker(stream, None).map(|(icc, _)| icc)
}

// Craft patch (tracked ICC profile)
/// Decodes the given ICC profile stream, recording the buffers in `tracker`.
///
/// The decoded profile counts against the limit until the returned handle is dropped.
pub fn decode_icc_with_tracker(
    stream: &[u8],
    tracker: Option<&AllocTracker>,
) -> Result<(Vec<u8>, Option<AllocHandle>)> {
    use std::num::Wrapping;

    const COMMON_TAGS: [&[u8]; 19] = [
        b"rTRC", b"rXYZ", b"cprt", b"wtpt", b"bkpt", b"rXYZ", b"gXYZ", b"bXYZ", b"kXYZ", b"rTRC",
        b"gTRC", b"bTRC", b"kTRC", b"chad", b"desc", b"chrm", b"dmnd", b"dmdd", b"lumi",
    ];

    const COMMON_DATA: [&[u8]; 8] = [
        b"XYZ ", b"desc", b"text", b"mluc", b"para", b"curv", b"sf32", b"gbd ",
    ];

    let mut tmp_cursor = Cursor::new(stream);
    let output_size = varint(&mut tmp_cursor)?;
    let commands_size = varint(&mut tmp_cursor)?;
    let stream_offset = tmp_cursor.position();
    if stream_offset + commands_size > stream.len() as u64 {
        return Err(Error::InvalidIccStream("invalid commands_size"));
    }

    if output_size > (1 << 28) {
        return Err(jxl_bitstream::Error::ProfileConformance("ICC output_size too large").into());
    }

    let (commands, data) = stream[stream_offset as usize..].split_at(commands_size as usize);
    let header_size = output_size.min(128) as usize;
    if data.len() < header_size {
        return Err(Error::InvalidIccStream("invalid output_size"));
    }
    let (header_data, mut data) = data.split_at(header_size);
    let mut commands_stream = Cursor::new(commands);
    let handle = track(tracker, output_size as usize)?;
    let mut out = Vec::with_capacity(output_size as usize);

    // Header
    for (idx, &e) in header_data.iter().enumerate() {
        let p = predict_header(idx, output_size as u32, header_data);
        out.push(p.wrapping_add(e));
    }
    if output_size <= 128 {
        return Ok((out, handle));
    }

    // Tag
    let v = varint(&mut commands_stream)?;
    if let Some(num_tags) = v.checked_sub(1) {
        if (output_size - 128) / 12 < num_tags {
            return Err(Error::InvalidIccStream("num_tags too large"));
        }
        let num_tags = num_tags as u32;
        check_room(&out, output_size, 4)?;
        out.extend_from_slice(&num_tags.to_be_bytes());

        // Craft patch (ICC command bounds). Keep offsets and sizes wide until checked.
        let mut prev_tagstart = u64::from(num_tags) * 12 + 128;
        let mut prev_tagsize = 0;

        loop {
            let mut command = 0u8;
            if commands_stream
                .read_exact(std::slice::from_mut(&mut command))
                .is_err()
            {
                break;
            }
            let tagcode = command & 63;
            let tag = match tagcode {
                0 => break,
                1 => {
                    if data.len() < 4 {
                        return Err(Error::InvalidIccStream("unexpected end of data stream"));
                    }
                    let (tag, next_data) = data.split_at(4);
                    data = next_data;
                    tag
                }
                2..=20 => COMMON_TAGS[(tagcode - 2) as usize],
                _ => return Err(Error::InvalidIccStream("invalid tagcode")),
            };

            let tagstart = if command & 64 == 0 {
                prev_tagstart + prev_tagsize
            } else {
                varint(&mut commands_stream)?
            };
            let tagsize = match tag {
                _ if command & 128 != 0 => varint(&mut commands_stream)?,
                b"rXYZ" | b"gXYZ" | b"bXYZ" | b"kXYZ" | b"wtpt" | b"bkpt" | b"lumi" => 20,
                _ => prev_tagsize,
            };
            if tagstart > output_size || tagsize > output_size - tagstart {
                return Err(Error::InvalidIccStream("ICC profile size mismatch"));
            }

            prev_tagstart = tagstart;
            prev_tagsize = tagsize;
            let tagstart = tagstart as u32;
            let tagsize = tagsize as u32;

            // Tag codes 2 and 3 write three tags of 12 bytes each.
            let entry_len = if matches!(tagcode, 2 | 3) { 36 } else { 12 };
            check_room(&out, output_size, entry_len)?;

            out.extend_from_slice(tag);
            out.extend_from_slice(&tagstart.to_be_bytes());
            out.extend_from_slice(&tagsize.to_be_bytes());
            if tagcode == 2 {
                out.extend_from_slice(b"gTRC");
                out.extend_from_slice(&tagstart.to_be_bytes());
                out.extend_from_slice(&tagsize.to_be_bytes());
                out.extend_from_slice(b"bTRC");
                out.extend_from_slice(&tagstart.to_be_bytes());
                out.extend_from_slice(&tagsize.to_be_bytes());
            } else if tagcode == 3 {
                out.extend_from_slice(b"gXYZ");
                out.extend_from_slice(&(tagstart + tagsize).to_be_bytes());
                out.extend_from_slice(&tagsize.to_be_bytes());
                out.extend_from_slice(b"bXYZ");
                out.extend_from_slice(&(tagstart + tagsize * 2).to_be_bytes());
                out.extend_from_slice(&tagsize.to_be_bytes());
            }
        }
    }

    // Main
    let mut command = 0u8;
    while commands_stream
        .read_exact(std::slice::from_mut(&mut command))
        .is_ok()
    {
        match command {
            1 => {
                let num = read_data_len(&mut commands_stream, data)?;
                let (bytes, next_data) = data.split_at(num);
                data = next_data;
                check_room(&out, output_size, num)?;
                out.extend_from_slice(bytes);
            }
            2 | 3 => {
                let num = read_data_len(&mut commands_stream, data)?;
                let (bytes, next_data) = data.split_at(num);
                data = next_data;
                check_room(&out, output_size, num)?;
                let _shuffled = track(tracker, num)?;
                let bytes = if command == 2 {
                    shuffle2(bytes)
                } else {
                    shuffle4(bytes)
                };
                out.extend_from_slice(&bytes);
            }
            4 => {
                let mut flags = 0u8;
                commands_stream
                    .read_exact(std::slice::from_mut(&mut flags))
                    .map_err(|_| Error::InvalidIccStream("stream is too short"))?;
                let width = ((flags & 3) + 1) as usize;
                let order = (flags >> 2) & 3;
                if width == 3 || order == 3 {
                    return Err(Error::InvalidIccStream("width == 3 || order == 3"));
                }

                let stride = if (flags & 16) == 0 {
                    width as u64
                } else {
                    let stride = varint(&mut commands_stream)?;
                    if stride < width as u64 {
                        return Err(Error::InvalidIccStream("stride < width"));
                    }
                    stride
                };
                if stride.saturating_mul(4) >= out.len() as u64 {
                    return Err(Error::InvalidIccStream("stride * 4 >= out.len()"));
                }
                let stride = stride as usize;

                let num = read_data_len(&mut commands_stream, data)?;
                let (bytes, next_data) = data.split_at(num);
                data = next_data;
                check_room(&out, output_size, num)?;
                let _shuffled = track(tracker, if width == 1 { 0 } else { num })?;
                let shuffled;
                let bytes = match width {
                    1 => bytes,
                    2 => {
                        shuffled = shuffle2(bytes);
                        &shuffled
                    }
                    4 => {
                        shuffled = shuffle4(bytes);
                        &shuffled
                    }
                    _ => unreachable!(),
                };

                for i in (0..num).step_by(width) {
                    let mut prev = [Wrapping(0u32); 3];
                    for (j, p) in prev[..=order as usize].iter_mut().enumerate() {
                        let offset = out.len() - stride * (j + 1);
                        let mut bytes = [0u8; 4];
                        bytes[(4 - width)..].copy_from_slice(&out[offset..][..width]);
                        p.0 = u32::from_be_bytes(bytes);
                    }
                    let p = match order {
                        0 => prev[0],
                        1 => Wrapping(2) * prev[0] - prev[1],
                        2 => Wrapping(3) * (prev[0] - prev[1]) + prev[2],
                        _ => unreachable!(),
                    };

                    for j in 0..width.min(num - i) {
                        let val = Wrapping(bytes[i + j] as u32) + (p >> (8 * (width - 1 - j)));
                        out.push(val.0 as u8);
                    }
                }
            }
            10 => {
                if data.len() < 12 {
                    return Err(Error::InvalidIccStream("stream is too short"));
                }
                check_room(&out, output_size, 20)?;
                out.extend_from_slice(&[b'X', b'Y', b'Z', b' ', 0, 0, 0, 0]);
                let (bytes, next_data) = data.split_at(12);
                data = next_data;
                out.extend_from_slice(bytes);
            }
            16..=23 => {
                check_room(&out, output_size, 8)?;
                out.extend_from_slice(COMMON_DATA[command as usize - 16]);
                out.extend_from_slice(&[0, 0, 0, 0]);
            }
            _ => {
                return Err(Error::InvalidIccStream("invalid command"));
            }
        }
    }
    if out.len() != output_size as usize {
        return Err(Error::InvalidIccStream("decoded ICC profile size mismatch"));
    }
    Ok((out, handle))
}

// Craft patch (tracked ICC profile)
#[cfg(test)]
mod tests {
    use super::*;

    /// Packs `(value, bit count)` fields, least significant bit first.
    fn pack(fields: &[(u64, usize)]) -> Vec<u8> {
        let bits: Vec<u8> = fields
            .iter()
            .flat_map(|&(value, count)| (0..count).map(move |bit| (value >> bit & 1) as u8))
            .collect();
        let mut bytes: Vec<u8> = bits
            .chunks(8)
            .map(|chunk| chunk.iter().rev().fold(0, |byte, bit| byte << 1 | bit))
            .collect();
        bytes.extend([0; 16]);
        bytes
    }

    /// An encoded profile of 60000 bytes, each 100, whose code takes no bits per byte.
    fn long_encoded_profile() -> Vec<u8> {
        pack(&[
            // Encoded size, 60000
            (3, 2),
            (60000 & 0xfff, 12),
            (1, 1),
            (60000 >> 12, 8),
            (0, 1),
            // No LZ77, one cluster for all contexts, prefix code, integers without extra bits
            (0, 1),
            (1, 1),
            (0, 2),
            (1, 1),
            (15, 4),
            // Alphabet of 256 symbols, of which only symbol 100 is used
            (1, 1),
            (7, 4),
            (127, 7),
            (1, 2),
            (0, 2),
            (100, 8),
        ])
    }

    /// A profile of 1132 bytes, the last 1000 of them shuffled.
    fn shuffled_profile() -> Vec<u8> {
        // Decoded size, size of the commands, no tags, end of the tags, shuffle 1000 bytes
        let mut stream = vec![0xec, 0x08, 5, 1, 0, 2, 0xe8, 0x07];
        stream.extend([0; 1128]);
        stream
    }

    /// Builds a stream declaring 128 to 255 output bytes with zeroed header and command data.
    fn short_profile(output_size: u8, commands: &[u8], data_size: usize) -> Vec<u8> {
        let mut stream = vec![output_size, 1, u8::try_from(commands.len()).unwrap()];
        stream.extend_from_slice(commands);
        stream.resize(stream.len() + 128 + data_size, 0);
        stream
    }

    #[test]
    fn encoded_profile_counts_against_the_limit() {
        let stream = long_encoded_profile();
        let read = |limit| {
            let tracker = AllocTracker::with_limit(limit);
            let result = read_icc_with_tracker(&mut Bitstream::new(&stream), Some(&tracker));
            (tracker, result)
        };

        assert!(matches!(read(59_999).1, Err(Error::Buffer(_))));

        let (tracker, result) = read(60_000);
        let (encoded_icc, handle) = result.unwrap();
        assert_eq!(encoded_icc, vec![100; 60_000]);
        assert!(tracker.alloc::<u8>(1).is_err());
        drop(handle);
        assert!(tracker.alloc::<u8>(60_000).is_ok());

        let untracked = read_icc(&mut Bitstream::new(&stream)).unwrap();
        assert_eq!(untracked, encoded_icc);
    }

    #[test]
    fn decoded_profile_counts_against_the_limit() {
        let stream = shuffled_profile();
        let decode = |limit| {
            let tracker = AllocTracker::with_limit(limit);
            let result = decode_icc_with_tracker(&stream, Some(&tracker));
            (tracker, result)
        };

        assert!(matches!(decode(1131).1, Err(Error::Buffer(_))));
        // The profile fits, but the copy that puts the bytes in order does not.
        assert!(matches!(decode(1132 + 999).1, Err(Error::Buffer(_))));

        let (tracker, result) = decode(1132 + 1000);
        let (icc, handle) = result.unwrap();
        assert_eq!(icc.len(), 1132);
        assert!(tracker.alloc::<u8>(1001).is_err());
        assert!(tracker.alloc::<u8>(1000).is_ok());
        drop(handle);
        assert!(tracker.alloc::<u8>(1132 + 1000).is_ok());

        assert_eq!(decode_icc(&stream).unwrap(), icc);
    }

    #[test]
    fn profile_does_not_grow_past_its_declared_size() {
        // 131 bytes are declared: the header takes 128 and the tag count 4.
        let mut stream = vec![0x83, 0x01, 1, 1];
        stream.extend([0; 128]);
        assert!(matches!(
            decode_icc(&stream),
            Err(Error::InvalidIccStream(
                "ICC command exceeds declared output size"
            ))
        ));

        // 144 bytes are declared: one tag fits after the tag count, and tag code 2 writes three.
        let mut stream = vec![0x90, 0x01, 2, 2, 2];
        stream.extend([0; 128]);
        assert!(matches!(
            decode_icc(&stream),
            Err(Error::InvalidIccStream(
                "ICC command exceeds declared output size"
            ))
        ));
    }

    // Craft patch (ICC command bounds).
    #[test]
    fn tag_offsets_and_sizes_are_checked_before_narrowing() {
        // Tag code 4 is cprt. Set its offset to 2^32 + 132 or its size to 2^32.
        let oversized_offset = [2, 0x44, 0x84, 0x81, 0x80, 0x80, 0x10];
        let oversized_size = [2, 0x84, 0x80, 0x80, 0x80, 0x80, 0x10];
        for commands in [oversized_offset, oversized_size] {
            let stream = short_profile(144, &commands, 0);
            assert!(matches!(
                decode_icc(&stream),
                Err(Error::InvalidIccStream("ICC profile size mismatch"))
            ));
        }
    }

    // Craft patch (ICC command bounds).
    #[test]
    fn tag_commands_can_end_only_at_the_declared_size() {
        assert_eq!(decode_icc(&short_profile(132, &[1], 0)).unwrap().len(), 132);
        assert!(matches!(
            decode_icc(&short_profile(133, &[1], 0)),
            Err(Error::InvalidIccStream("decoded ICC profile size mismatch"))
        ));
    }

    // Craft patch (ICC command bounds).
    #[test]
    fn main_command_lengths_and_stride_are_checked_before_narrowing() {
        let wide = [0x81, 0x80, 0x80, 0x80, 0x10]; // Encodes 2^32 + 1.
        for prefix in [&[0, 1][..], &[0, 2], &[0, 3], &[0, 4, 0]] {
            let commands = [prefix, &wide].concat();
            let stream = short_profile(129, &commands, 1);
            assert!(matches!(
                decode_icc(&stream),
                Err(Error::InvalidIccStream("stream is too short"))
            ));
        }
        let commands = [&[0, 4, 16][..], &wide, &[1]].concat();
        let stream = short_profile(129, &commands, 1);
        assert!(matches!(
            decode_icc(&stream),
            Err(Error::InvalidIccStream("stride * 4 >= out.len()"))
        ));
    }

    #[test]
    fn main_commands_cannot_exceed_the_declared_output_size() {
        for (command, data_size) in [
            (&[1, 2][..], 2),
            (&[2, 2], 2),
            (&[3, 2], 2),
            (&[4, 1, 2], 2),
            (&[10], 12),
            (&[16], 0),
        ] {
            let commands = [&[0][..], command].concat();
            let stream = short_profile(129, &commands, data_size);
            let tracker = AllocTracker::with_limit(129);
            assert!(
                matches!(
                    decode_icc_with_tracker(&stream, Some(&tracker)),
                    Err(Error::InvalidIccStream(
                        "ICC command exceeds declared output size"
                    ))
                ),
                "command {}",
                command[0]
            );
            assert!(tracker.alloc::<u8>(129).is_ok());
        }
    }

    #[test]
    fn predictor_shuffle_has_its_own_scratch_charge() {
        let stream = short_profile(130, &[0, 4, 1, 2], 2);
        let tracker = AllocTracker::with_limit(131);
        assert!(matches!(
            decode_icc_with_tracker(&stream, Some(&tracker)),
            Err(Error::Buffer(_))
        ));
        assert!(tracker.alloc::<u8>(131).is_ok());

        tracker.expand_limit(1);
        let (profile, handle) = decode_icc_with_tracker(&stream, Some(&tracker)).unwrap();
        assert_eq!(profile.len(), 130);
        assert!(tracker.alloc::<u8>(2).is_ok());
        drop(handle);
        assert!(tracker.alloc::<u8>(132).is_ok());
    }
}
