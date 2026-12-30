//! The `av1C` record a stream's own sequence header states, for a file whose record is empty.

use super::Av1Config;
use crate::bitstream::{BitReader, Result};
use crate::isobmff::error;

const SEQUENCE_HEADER: u8 = 1;
/// `obu_has_size_field` in an OBU header.
const HAS_SIZE: u8 = 2;

impl Av1Config {
    /// [`Av1Config::parse`], and [`Av1Config::unstated`] for an empty box: ffmpeg writes one when
    /// the `moov` goes out before the first picture is encoded.
    pub(crate) fn of_box(payload: &[u8]) -> error::Result<Self> {
        if payload.is_empty() { Ok(Self::unstated()) } else { Self::parse(payload) }
    }

    /// What an empty `av1C` is read as: 8-bit 4:2:0, Main profile.
    pub(crate) fn unstated() -> Self {
        Av1Config { chroma_subsampling_x: true, chroma_subsampling_y: true, ..Default::default() }
    }

    /// The configuration of the sequence header in `obus`, the start of a sample (AV1
    /// specification 5.3 to 5.5), which `config_obus` then holds with its size, as `av1C` requires.
    /// `None` without a whole one.
    pub(crate) fn from_stream(mut obus: &[u8]) -> Option<Self> {
        while let Some(&header) = obus.first() {
            let start = 1 + usize::from(header & 4 != 0);
            // An OBU without a size runs to the end of the sample.
            let has_size = header & HAS_SIZE != 0;
            let (size, sized) = if has_size { leb128(obus.get(start..)?)? } else { (obus.len().checked_sub(start)?, 0) };
            let end = (start + sized).checked_add(size)?;
            let payload = obus.get(start + sized..end)?;
            if (header >> 3) & 0xF == SEQUENCE_HEADER {
                let mut config = sequence_header(&mut BitReader::new(payload)).ok()?;
                config.config_obus = obus.get(..start)?.to_vec();
                if has_size {
                    config.config_obus.extend(obus.get(start..start + sized)?);
                } else {
                    *config.config_obus.first_mut()? |= HAS_SIZE;
                    write_leb128(size, &mut config.config_obus);
                }
                config.config_obus.extend(payload);
                return Some(config);
            }
            obus = obus.get(end..)?;
        }
        None
    }
}

/// A `leb128()` that fits an OBU size (32 bits), and its length.
fn leb128(bytes: &[u8]) -> Option<(usize, usize)> {
    let mut value = 0u64;
    for (i, b) in bytes.iter().take(8).enumerate() {
        value |= u64::from(b & 0x7F) << (7 * i);
        if b & 0x80 == 0 {
            return Some((usize::try_from(u32::try_from(value).ok()?).ok()?, i + 1));
        }
    }
    None
}

fn write_leb128(mut value: usize, out: &mut Vec<u8>) {
    while value > 0x7F {
        out.push((value & 0x7F) as u8 | 0x80);
        value >>= 7;
    }
    out.push(value as u8);
}

/// `sequence_header_obu()` (5.5.1), all of it but the trailing bits.
fn sequence_header(r: &mut BitReader<'_>) -> Result<Av1Config> {
    let seq_profile = r.read_bits(3)? as u8;
    r.read_bits(1)?; // still_picture
    let reduced = flag(r)?;
    let (seq_level_idx_0, seq_tier_0) = if reduced { (r.read_bits(5)? as u8, false) } else { operating_points(r)? };
    let (width_bits, height_bits) = (r.read_bits(4)? + 1, r.read_bits(4)? + 1);
    r.read_bits(width_bits)?;
    r.read_bits(height_bits)?;
    if !reduced && flag(r)? {
        r.read_bits(7)?; // frame id lengths
    }
    r.read_bits(3)?; // use_128x128_superblock, enable_filter_intra, enable_intra_edge_filter
    if !reduced {
        inter_tools(r)?;
    }
    r.read_bits(3)?; // enable_superres, enable_cdef, enable_restoration
    let mut config = Av1Config { seq_profile, seq_level_idx_0, seq_tier_0, ..Default::default() };
    color_config(r, &mut config)?;
    r.read_bits(1)?; // film_grain_params_present
    Ok(config)
}

/// The timing information and the operating points: the first one's level and tier.
fn operating_points(r: &mut BitReader<'_>) -> Result<(u8, bool)> {
    // buffer_delay_length_minus_1 + 1, when there is a decoder model
    let mut delay_bits = None;
    if flag(r)? {
        r.read_bits(64)?; // num_units_in_display_tick, time_scale
        if flag(r)? {
            // num_ticks_per_picture_minus_1, uvlc()
            let mut zeros = 0;
            while !flag(r)? {
                zeros += 1;
            }
            if zeros < 32 {
                r.read_bits(zeros)?;
            }
        }
        if flag(r)? {
            delay_bits = Some(r.read_bits(5)? + 1);
            r.read_bits(42)?; // num_units_in_decoding_tick and two lengths
        }
    }
    let display_delay = flag(r)?;
    let mut first = None;
    for _ in 0..=r.read_bits(5)? {
        r.read_bits(12)?; // operating_point_idc
        let level = r.read_bits(5)? as u8;
        let tier = level > 7 && flag(r)?;
        if let Some(bits) = delay_bits
            && flag(r)?
        {
            r.read_bits(2 * bits + 1)?;
        }
        if display_delay && flag(r)? {
            r.read_bits(4)?;
        }
        first.get_or_insert((level, tier));
    }
    Ok(first.unwrap_or_default())
}

fn inter_tools(r: &mut BitReader<'_>) -> Result<()> {
    r.read_bits(4)?; // interintra, masked, warped motion, dual filter
    let order_hint = flag(r)?;
    if order_hint {
        r.read_bits(2)?;
    }
    // seq_choose_screen_content_tools, or seq_force_screen_content_tools
    let screen_content = flag(r)? || flag(r)?;
    // seq_choose_integer_mv, or seq_force_integer_mv
    if screen_content && !flag(r)? {
        r.read_bits(1)?;
    }
    if order_hint {
        r.read_bits(3)?;
    }
    Ok(())
}

/// `color_config()` (5.5.2).
fn color_config(r: &mut BitReader<'_>, c: &mut Av1Config) -> Result<()> {
    const SRGB: [u32; 3] = [1, 13, 0];
    c.high_bitdepth = flag(r)?;
    c.twelve_bit = c.seq_profile == 2 && c.high_bitdepth && flag(r)?;
    c.monochrome = c.seq_profile != 1 && flag(r)?;
    let color = if flag(r)? { [r.read_bits(8)?, r.read_bits(8)?, r.read_bits(8)?] } else { [2; 3] };
    if c.monochrome {
        (c.chroma_subsampling_x, c.chroma_subsampling_y) = (true, true);
        return Ok(());
    }
    if color == SRGB {
        r.read_bits(1)?; // separate_uv_delta_q
        return Ok(());
    }
    r.read_bits(1)?; // color_range
    (c.chroma_subsampling_x, c.chroma_subsampling_y) = match c.seq_profile {
        0 => (true, true),
        1 => (false, false),
        _ if c.twelve_bit => {
            let x = flag(r)?;
            (x, x && flag(r)?)
        }
        _ => (true, false),
    };
    if c.chroma_subsampling_x && c.chroma_subsampling_y {
        c.chroma_sample_position = r.read_bits(2)? as u8;
    }
    r.read_bits(1)?; // separate_uv_delta_q
    Ok(())
}

fn flag(r: &mut BitReader<'_>) -> Result<bool> {
    Ok(r.read_bits(1)? == 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `av1C` records ffmpeg wrote for a libaom test pattern, their sequence header at byte 4.
    const RECORDS: [&str; 8] = [
        "81000c000a0a00000003b4ff736be401",       // 4:2:0
        "81004c000a0a00000003b4ff736be501",       // 10-bit
        "812000000a0a20000003b4ff736be408",       // 4:4:4
        "814068000a0b40000003b4ff736be58880",     // 4:2:2, 12-bit
        "81001c000a0a00000003b4ff736be4a8",       // gray
        "812000000a0d20000003b4ff736be480868010", // sRGB
        // with a tick rate, with and without ticks per picture
        "81004c000a13040000000400000067000000769fee6d7ca020",
        "81004c000a13040000000400000064000000ed3fdcdaf94040",
    ];

    fn bytes(hex: &str) -> Vec<u8> {
        (0..hex.len()).step_by(2).map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap()).collect()
    }

    #[test]
    fn the_stream_states_the_record_ffmpeg_writes() {
        for record in RECORDS.map(bytes) {
            // a temporal delimiter, the header, and the start of a frame that is cut off
            let sample = [&[0x12, 0][..], &record[4..], &[0x32, 0x7F, 1]].concat();
            assert_eq!(Av1Config::from_stream(&sample), Some(Av1Config::parse(&record).unwrap()), "{record:02x?}");
            for end in 0..2 + record.len() - 4 {
                assert_eq!(Av1Config::from_stream(&sample[..end]), None);
            }
        }
    }

    #[test]
    fn a_header_that_runs_to_the_end_of_the_sample_is_stored_with_its_size() {
        for record in RECORDS.map(bytes) {
            // The same header without its size field.
            let sample = [&[record[4] & !HAS_SIZE][..], &record[6..]].concat();
            assert_eq!(Av1Config::from_stream(&sample), Some(Av1Config::parse(&record).unwrap()), "{record:02x?}");
        }
    }

    #[test]
    fn a_header_that_ends_after_the_chroma_format_is_not_whole() {
        assert_eq!(Av1Config::from_stream(&[0x0A, 4, 0x18, 0, 0, 0]), None);
    }
}
