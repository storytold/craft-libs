//! Sun / NeXT audio files (`.au`, `.snd`; `au(4)` in the Solaris man pages): a header of six
//! big-endian 32-bit fields, a text of any length, and big-endian samples up to the end.

use super::source::Src;
use crate::pcm::{PcmKind, be_u32};
use crate::{AudioError, AudioInfo, ChannelLayout, CodecId, Container, Result, SampleFormat};

/// The fixed fields: `.snd`, where the samples start, their length, encoding, rate and channels.
const HEADER: u64 = 24;
/// The length of a file whose writer did not know it (written to a pipe).
const UNKNOWN_LENGTH: u32 = u32::MAX;
const MAX_SAMPLE_RATE: u32 = 10_000_000;

/// The 16-bit value of a byte of a G.711 file.
pub(crate) type Expand = fn(u8) -> i16;

pub(crate) struct AuLayout {
    pub info: AudioInfo,
    /// What a sample is, once `expand` has made it linear.
    pub kind: PcmKind,
    pub expand: Option<Expand>,
    pub data_start: u64,
    /// Bytes a frame takes in the file.
    pub frame_bytes: u64,
}

/// True when the bytes start like a Sun audio file.
pub(crate) fn is_au(b: &[u8]) -> bool {
    b.starts_with(b".snd")
}

/// Read the header of the Sun audio file in `src`.
pub(crate) fn parse(src: &Src<'_>) -> Result<AuLayout> {
    let cut_short = || AudioError::Malformed("Sun audio header cut short".into());
    let size = src.size();
    if size < HEADER {
        return Err(cut_short());
    }
    let header = src.read(0, HEADER as usize)?;
    let field = |i: usize| be_u32(&header, i * 4).ok_or_else(cut_short);
    let (start, length, encoding, rate, channels) = (u64::from(field(1)?), field(2)?, field(3)?, field(4)?, field(5)?);
    if start < HEADER {
        return Err(AudioError::Malformed(format!("Sun audio samples start at {start}, inside the header")));
    }
    if !(1..=MAX_SAMPLE_RATE).contains(&rate) {
        return Err(AudioError::Malformed(format!("Sun audio sample rate {rate} out of range")));
    }
    let channels =
        u16::try_from(channels).ok().filter(|&c| c > 0).ok_or_else(|| AudioError::Malformed(format!("Sun audio with {channels} channels")))?;
    let int = |bytes| PcmKind::Int { bytes, big_endian: true, unsigned: false };
    let float = |bytes| PcmKind::Float { bytes, big_endian: true };
    let (codec, kind, sample_format, expand): (_, _, _, Option<Expand>) = match encoding {
        1 => (CodecId::MuLaw, int(2), SampleFormat::Compressed, Some(mu_law)),
        2 => (CodecId::Pcm, int(1), SampleFormat::Int8, None),
        3 => (CodecId::Pcm, int(2), SampleFormat::Int16, None),
        4 => (CodecId::Pcm, int(3), SampleFormat::Int24, None),
        5 => (CodecId::Pcm, int(4), SampleFormat::Int32, None),
        6 => (CodecId::Pcm, float(4), SampleFormat::Float32, None),
        7 => (CodecId::Pcm, float(8), SampleFormat::Float64, None),
        27 => (CodecId::ALaw, int(2), SampleFormat::Compressed, Some(a_law)),
        other => return Err(AudioError::Unsupported(format!("Sun audio encoding {other}"))),
    };
    let there =
        size.checked_sub(start).ok_or_else(|| AudioError::Malformed(format!("Sun audio samples start at {start}, past the end of the file")))?;
    let length = if length == UNKNOWN_LENGTH { there } else { u64::from(length).min(there) };
    let frame_bytes = (if expand.is_some() { 1 } else { kind.bytes() as u64 }) * u64::from(channels);
    let layout = match channels {
        1 => ChannelLayout::MONO,
        2 => ChannelLayout::STEREO,
        // The format gives further channels no speakers.
        n => ChannelLayout::unordered(n),
    };
    let info = AudioInfo::new(Container::Au, codec, sample_format, rate, layout, length / frame_bytes);
    Ok(AuLayout { info, kind, expand, data_start: start, frame_bytes })
}

/// A µ-law byte (ITU-T G.711) as a 16-bit sample.
fn mu_law(byte: u8) -> i16 {
    const BIAS: i16 = 0x84;
    let byte = !byte;
    let size = ((i16::from(byte & 0x0F) << 3) + BIAS) << ((byte >> 4) & 7);
    if byte & 0x80 == 0 { size - BIAS } else { BIAS - size }
}

/// An A-law byte (ITU-T G.711) as a 16-bit sample.
fn a_law(byte: u8) -> i16 {
    let byte = byte ^ 0x55;
    let step = (i16::from(byte & 0x0F) << 4) + 8;
    let size = match (byte >> 4) & 7 {
        0 => step,
        segment => (step + 0x100) << (segment - 1),
    };
    if byte & 0x80 == 0 { -size } else { size }
}
