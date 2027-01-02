//! The sound in a DV frame's audio DIF blocks: 16-bit linear in two channels (four at 50 Mb/s), or the four
//! 12-bit nonlinear channels of consumer DV.

use super::{DIF_BLOCK, Error, Result, SEQUENCE, System};

/// Audio DIF blocks in a DIF sequence: every 16th block from the 7th.
const BLOCKS: usize = 9;
/// Bytes of a block's ID and its AAUX pack, before the sound.
const SOUND_AT: usize = 8;
/// Bytes of sound in an audio DIF block.
const SOUND: usize = DIF_BLOCK - SOUND_AT;

/// The bytes of a frame that hold the first AAUX source pack: enough for [`audio_header`] to tell a frame's rate and
/// number of samples, when they are not damaged or marked as having no valid sound.
pub const AUDIO_HEADER_BYTES: usize = 55 * DIF_BLOCK;

/// What a frame's AAUX source packs say about its sound.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AudioHeader {
    /// Samples a second: 48 000, 44 100 or 32 000.
    pub sample_rate: u32,
    /// Samples of each channel in this frame. It varies from frame to frame: the sound's clock need not be locked to
    /// the picture's.
    pub samples: usize,
    /// 16 (linear) or 12 (nonlinear, 16 bits when expanded).
    pub bits: u8,
    /// Channels the frame has room for: 2, or 4 (12-bit sound, and 50 Mb/s). They are pairs: 1 and 2, 3 and 4.
    pub channels: usize,
    /// The channels that hold sound, as far as the bytes read tell: a channel whose source pack says it has none, or
    /// whose pack is not in those bytes, is `false`. Camcorders leave channels 3 and 4 for sound added later.
    pub recorded: [bool; 4],
}

/// A frame's sound.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Audio {
    /// What the frame says about it.
    pub header: AudioHeader,
    /// The samples of each channel, [`AudioHeader::samples`] long: 0 where the recorder marked a sample as an error,
    /// where a DIF sequence is marked as having no valid sound, and in the channels that hold none.
    pub channels: Vec<Vec<i16>>,
}

/// One AAUX source pack (ST 314 Table 16), read.
struct SourcePack {
    header: AudioHeader,
    /// The audio blocks in the frame.
    blocks: usize,
    /// Its own audio block holds sound.
    recorded: bool,
}

/// DIF sequences of one audio block: half a DIF channel.
fn block_sequences(system: System) -> usize {
    system.sequences() / 2
}

/// The system in the header DIF block of `frame` (DSF).
fn system(frame: &[u8]) -> Result<System> {
    match frame.get(..4) {
        Some(&[id, _, _, dsf]) if id >> 5 == 0 => Ok(if dsf & 0x80 != 0 { System::Lines625 } else { System::Lines525 }),
        Some(_) => Err(Error::Invalid("the frame does not start with a header DIF block".to_owned())),
        None => Err(Error::Invalid("the frame is too short".to_owned())),
    }
}

/// Reads an AAUX source pack.
fn source_pack(pack: [u8; 5], system: System) -> Result<SourcePack> {
    let [_, size, mode, kind, format] = pack;
    // SMP, and the least number of samples in a frame, which AF SIZE counts from.
    let (sample_rate, least) = match (format >> 3 & 0x07, system) {
        (0, System::Lines525) => (48_000, 1_580),
        (0, System::Lines625) => (48_000, 1_896),
        (1, System::Lines525) => (44_100, 1_452),
        (1, System::Lines625) => (44_100, 1_742),
        (2, System::Lines525) => (32_000, 1_053),
        (2, System::Lines625) => (32_000, 1_264),
        (other, _) => return Err(Error::Unsupported(format!("sampling frequency {other:03b} of the sound"))),
    };
    let bits = match format & 0x07 {
        0 => 16,
        1 => 12,
        other => return Err(Error::Unsupported(format!("quantization {other:03b} of the sound"))),
    };
    let blocks = match kind & 0x1F {
        0 => 2,
        2 => 4,
        other => return Err(Error::Unsupported(format!("signal type {other:05b} of the sound"))),
    };
    let samples = least + usize::from(size & 0x3F);
    let sample_bytes = if bits == 12 { 3 } else { 2 };
    if samples > block_sequences(system) * BLOCKS * (SOUND / sample_bytes) {
        return Err(Error::Invalid(format!("{samples} samples of sound in a frame")));
    }
    let channels = if bits == 12 { (2 * blocks).min(4) } else { blocks };
    Ok(SourcePack { header: AudioHeader { sample_rate, samples, bits, channels, recorded: [false; 4] }, blocks, recorded: mode & 0x0F != 0x0F })
}

/// Whether DIF sequence `sequence`'s header DIF block marks its sound as valid (TF1, the top bit of byte 5, is 0).
fn valid(frame: &[u8], sequence: usize) -> bool {
    frame.get(sequence * SEQUENCE + 5).is_some_and(|&byte| byte & 0x80 == 0)
}

/// The first AAUX source pack that can be read in the valid DIF sequences of audio block `block`, or why the first
/// one found cannot be.
fn find_pack(frame: &[u8], system: System, block: usize) -> Result<Option<SourcePack>> {
    let mut problem = None;
    let sequences = block_sequences(system);
    for sequence in (block * sequences..(block + 1) * sequences).filter(|&s| valid(frame, s)) {
        for dif in 0..BLOCKS {
            let at = sequence * SEQUENCE + (6 + 16 * dif) * DIF_BLOCK + 3;
            let Some(pack) = frame.get(at..at + 5).and_then(|b| <[u8; 5]>::try_from(b).ok()) else { break };
            if pack[0] != 0x50 {
                continue;
            }
            match source_pack(pack, system) {
                Ok(found) => return Ok(Some(found)),
                Err(e) => problem = problem.or(Some(e)),
            }
        }
    }
    problem.map_or(Ok(None), Err)
}

/// Reads what the DV frame `frame` says about its sound; `None` when it has none. Its first [`AUDIO_HEADER_BYTES`]
/// are enough for the rate and the number of samples; [`AudioHeader::recorded`] needs the whole frame.
///
/// `None` for the start of a DVCPRO50 frame does not mean that the whole frame has no sound: when all of its first DIF
/// channel is marked as having no valid sound, only the whole frame shows that of channels 3 and 4.
///
/// # Errors
/// When the bytes do not start with a header DIF block, and [`Error::Unsupported`] for a kind of sound this does not
/// read (DVCPRO HD's, for one).
pub fn audio_header(frame: &[u8]) -> Result<Option<AudioHeader>> {
    Ok(layout(frame, system(frame)?)?.map(|(header, _)| header))
}

/// The header of the frame's sound, and its audio blocks. The first audio block with a pack describes them all. When
/// the first DIF channel has none, the second one is asked, if `frame` holds it: its header DIF block's ID has FSC = 1
/// (Table 1), which that of a 25 Mb/s stream's next frame has not.
fn layout(frame: &[u8], system: System) -> Result<Option<(AudioHeader, usize)>> {
    let mut found: Option<(AudioHeader, usize)> = None;
    let mut problem = None;
    let mut block = 0;
    let second = frame.get(2 * block_sequences(system) * SEQUENCE + 1).is_some_and(|&byte| byte & 0x08 != 0);
    while block < found.map_or(if second { 4 } else { 2 }, |(_, blocks)| blocks) {
        match find_pack(frame, system, block) {
            Ok(Some(pack)) if block < pack.blocks => {
                let (header, _) = found.get_or_insert((pack.header, pack.blocks));
                let each = if header.bits == 12 { 2 } else { 1 };
                for channel in header.recorded.iter_mut().skip(block * each).take(each) {
                    *channel = pack.recorded;
                }
            }
            Ok(_) => {}
            Err(e) => problem = problem.or(Some(e)),
        }
        block += 1;
    }
    match (found, problem) {
        (None, Some(e)) => Err(e),
        (found, _) => Ok(found),
    }
}

/// Decodes the sound of the DV frame `frame`; `None` when it has none.
///
/// # Errors
/// As [`audio_header`], and when the frame is shorter than its header says.
pub fn audio(frame: &[u8]) -> Result<Option<Audio>> {
    let system = system(frame)?;
    let sequences = block_sequences(system);
    // Two audio blocks at the least, whether or not a pack in them can be read.
    let long_enough = |blocks: usize| {
        let needed = blocks * sequences * SEQUENCE;
        if frame.len() < needed { Err(Error::Invalid(format!("the frame has {} bytes, not the {needed} of its sound", frame.len()))) } else { Ok(()) }
    };
    long_enough(2)?;
    let Some((header, blocks)) = layout(frame, system)? else { return Ok(None) };
    long_enough(blocks)?;
    let mut channels = vec![vec![0i16; header.samples]; header.channels];
    let each = if header.bits == 12 { 2 } else { 1 };
    for (block, channels) in channels.chunks_mut(each).enumerate() {
        if !header.recorded.get(block * each).is_some_and(|&recorded| recorded) {
            continue;
        }
        let valid: Vec<bool> = (0..sequences).map(|s| valid(frame, block * sequences + s)).collect();
        for n in 0..header.samples {
            let (sequence, dif, word) = place(n, sequences);
            if !valid.get(sequence).is_some_and(|&valid| valid) {
                continue;
            }
            let start = (block * sequences + sequence) * SEQUENCE + (6 + 16 * dif) * DIF_BLOCK + SOUND_AT;
            match channels {
                [channel] => {
                    let at = start + 2 * word;
                    if let (Some(&[high, low]), Some(sample)) = (frame.get(at..at + 2), channel.get_mut(n)) {
                        // 8000h marks an error (§4.6.2.1.3).
                        *sample = Some(i16::from_be_bytes([high, low])).filter(|&v| v != i16::MIN).unwrap_or(0);
                    }
                }
                [first, second] => {
                    let at = start + 3 * word;
                    if let (Some(&[a, b, low]), Some(first), Some(second)) = (frame.get(at..at + 3), first.get_mut(n), second.get_mut(n)) {
                        *first = expand(u16::from(a) << 4 | u16::from(low >> 4));
                        *second = expand(u16::from(b) << 4 | u16::from(low & 0x0F));
                    }
                }
                _ => {}
            }
        }
    }
    Ok(Some(Audio { header, channels }))
}

/// Where sample `n` is (ST 314 §4.6.2.2): its DIF sequence in the audio block, its audio DIF block in that, and its
/// place among the samples there.
fn place(n: usize, sequences: usize) -> (usize, usize, usize) {
    let round = BLOCKS * sequences;
    ((n / 3 + 2 * (n % 3)) % sequences, 3 * (n % 3) + n % round / (round / 3), n / round)
}

/// The 16-bit value of a 12-bit nonlinear sample (RFC 3190 Table 1, back from Y to X; the least of the values that
/// are coded alike, and for negative ones the greatest). 800h marks an error, as 8000h does in 16 bits.
fn expand(code: u16) -> i16 {
    let code = code & 0x0FFF;
    if code == 0x800 {
        return 0;
    }
    // Negative codes mirror the others: -1 - y stands for -1 - x.
    let negative = code & 0x800 != 0;
    let y = if negative { 0x0FFF - code } else { code };
    let x = match (y >> 8).saturating_sub(1) {
        0 => y,
        shift => (y - (shift << 8)) << shift,
    };
    // `x` is at most 7FC0h.
    let x = i16::try_from(x).unwrap_or(i16::MAX);
    if negative { -1 - x } else { x }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_sample_has_a_place_of_its_own() {
        for (sequences, sample_bytes) in [(5, 2), (6, 2), (5, 3), (6, 3)] {
            let words = SOUND / sample_bytes;
            let mut seen = vec![false; sequences * BLOCKS * words];
            for n in 0..seen.len() {
                let (sequence, dif, word) = place(n, sequences);
                assert!(sequence < sequences && dif < BLOCKS && word < words, "sample {n}");
                let slot = &mut seen[(sequence * BLOCKS + dif) * words + word];
                assert!(!*slot, "sample {n} shares its place");
                *slot = true;
            }
        }
    }

    /// Compressing (RFC 3190 Table 1) what a code expands to gives the code back, and louder codes are louder.
    #[test]
    fn twelve_bit_codes_expand_to_values_that_compress_to_them() {
        let compress = |x: i32| -> i32 {
            let (magnitude, negative) = if x < 0 { (-1 - x, true) } else { (x, false) };
            let shift = (0..7).find(|&s| magnitude < 0x200 << s).expect("a 16-bit value");
            let y = (magnitude >> shift) + (shift << 8);
            if negative { -1 - y } else { y }
        };
        let values: Vec<i32> = (-0x7FF..0x800).map(|y: i32| i32::from(expand((y & 0x0FFF) as u16))).collect();
        assert!(values.windows(2).all(|pair| pair[0] < pair[1]));
        assert!(values.iter().zip(-0x7FF..).all(|(&x, y)| compress(x) == y));
    }
}
