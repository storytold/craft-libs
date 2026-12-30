//! Native CAF reader (Apple "Core Audio Format Specification" 1.0): big-endian chunks after an 8-byte file header.

use super::source::{Src, io_error};
use crate::pcm::{PcmKind, be_u32, be_u64};
use crate::{AudioError, ChannelLayout, CodecId, Result, SampleFormat};
use craft_media::ByteSource;

const MAX_SAMPLE_RATE: f64 = 10_000_000.0;
/// The most chunks read, so a file of empty ones is not walked for long.
const MAX_CHUNKS: usize = 100_000;
/// The most bytes read of a magic cookie or a channel layout; known ones take a few hundred at most.
const MAX_SMALL_CHUNK: u64 = 1 << 20;

/// What a CAF file holds: linear PCM, or packets of a codec [`crate::TrackDecoder`] decodes.
pub(super) struct CafFile {
    /// Frames a second, of the stored audio.
    pub rate: u32,
    pub channels: u16,
    /// The speakers the `chan` chunk names, when they come in WAV order.
    pub layout: ChannelLayout,
    pub audio: Audio,
}

pub(super) enum Audio {
    Pcm { kind: PcmKind, format: SampleFormat, start: u64, len: u64 },
    Packets(Packets),
}

pub(super) struct Packets {
    pub codec: CodecId,
    /// The magic cookie as [`crate::TrackDecoder`] takes it: an AudioSpecificConfig, or ALAC's cookie.
    pub extradata: Vec<u8>,
    /// Each packet's place in the file, its bytes and its frames.
    pub packets: Vec<(u64, u32, u32)>,
    /// Decoded frames to skip at the start.
    pub priming: u64,
    /// Decoded frames of the last packet that are not audio.
    pub remainder: u64,
    /// Frames of audio between the two; 0 when the file does not say.
    pub valid: u64,
}

/// The `desc` chunk.
struct Description {
    rate: u32,
    format: [u8; 4],
    flags: u32,
    bytes_per_packet: u32,
    frames_per_packet: u32,
    channels: u16,
    bits: u32,
}

/// Read `src`; `None` when it is no CAF file, holds a codec that is not read here, or lacks something it needs. A
/// chunk header or packet table that the source fails to read is an error.
pub(super) fn parse(src: &Src<'_>) -> Option<Result<CafFile>> {
    if &src.tag(0)? != b"caff" || src.bytes(4, 2)? != [0, 1] {
        return None;
    }
    let total = src.size();
    let mut desc = None;
    let (mut data, mut table, mut cookie, mut layout) = (None, None, Vec::new(), None);
    let mut pos = 8u64;
    for _ in 0..MAX_CHUNKS {
        if total.saturating_sub(pos) < 12 {
            break;
        }
        let header = match src.read(pos, 12) {
            Ok(header) => header,
            Err(e) => return Some(Err(e)),
        };
        let (kind, declared, body) = (header.get(..4)?, be_u64(&header, 4)?, pos + 12);
        let left = total.saturating_sub(body);
        // A size of -1 says that the data runs to the end of the file; a file cut short ends early too.
        let len = declared.min(left);
        let small = usize::try_from(len.min(MAX_SMALL_CHUNK)).ok()?;
        match kind {
            b"desc" => desc = desc.or_else(|| description(&src.bytes(body, small)?)),
            // The audio follows a 32-bit edit count.
            b"data" => data = data.or(Some((body + 4, len.saturating_sub(4)))),
            b"pakt" => table = Some((body, len)),
            b"kuki" => cookie = src.bytes(body, small)?,
            b"chan" => layout = Some(speakers(&src.bytes(body, small)?)),
            _ => {}
        }
        if declared >= left {
            break;
        }
        pos = body + declared;
    }
    let (desc, (start, len)) = (desc?, data?);
    let layout = match layout {
        Some(mask) => ChannelLayout::from_mask_and_channels(mask, desc.channels),
        // One or two channels need no `chan` chunk; more have no default order.
        None if desc.channels <= 2 => ChannelLayout::default_for(desc.channels),
        None => ChannelLayout::unordered(desc.channels),
    };
    let audio = if &desc.format == b"lpcm" {
        let (kind, format) = pcm_kind(&desc)?;
        Audio::Pcm { kind, format, start, len }
    } else {
        let (at, size) = table?;
        let table = match packet_table(src, at, size) {
            Ok(table) => table,
            Err(e) => return Some(Err(e)),
        };
        let packets = packets(&desc, cookie, &table, start, len)?;
        if packets.packets.is_empty() && len > 0 {
            return Some(Err(AudioError::Malformed("the CAF packet table has no packets for the audio".into())));
        }
        Audio::Packets(packets)
    };
    Some(Ok(CafFile { rate: desc.rate, channels: desc.channels, layout, audio }))
}

/// The `len` bytes of the packet table at `at`. Only the file's size limits them, so the memory may not be there.
fn packet_table(src: &Src<'_>, at: u64, len: u64) -> Result<Vec<u8>> {
    let too_large = || AudioError::TooLarge("the CAF packet table does not fit in memory".into());
    let len = usize::try_from(len).map_err(|_| too_large())?;
    let mut table = Vec::new();
    table.try_reserve_exact(len).map_err(|_| too_large())?;
    table.resize(len, 0);
    src.read_at(at, &mut table).map_err(io_error)?;
    Ok(table)
}

fn description(b: &[u8]) -> Option<Description> {
    let rate = f64::from_bits(be_u64(b, 0)?);
    let word = |at: usize| be_u32(b, at);
    Some(Description {
        rate: (1.0..=MAX_SAMPLE_RATE).contains(&rate).then_some(rate.round() as u32)?,
        format: *b.get(8..12)?.first_chunk()?,
        flags: word(12)?,
        bytes_per_packet: word(16)?,
        frames_per_packet: word(20)?,
        channels: u16::try_from(word(24)?).ok().filter(|&n| n > 0)?,
        bits: word(28)?,
    })
}

/// How the samples of a `lpcm` file are stored. Fewer bits than their bytes hold are in the high ones.
fn pcm_kind(desc: &Description) -> Option<(PcmKind, SampleFormat)> {
    let channels = u32::from(desc.channels);
    if desc.frames_per_packet != 1 || !desc.bytes_per_packet.is_multiple_of(channels) {
        return None;
    }
    let bytes = desc.bytes_per_packet / channels;
    let (float, big_endian) = (desc.flags & 1 != 0, desc.flags & 2 == 0);
    if desc.bits == 0 || desc.bits.div_ceil(8) > bytes {
        return None;
    }
    Some(match (float, bytes) {
        (true, 4) if desc.bits == 32 => (PcmKind::Float { bytes: 4, big_endian }, SampleFormat::Float32),
        (true, 8) if desc.bits == 64 => (PcmKind::Float { bytes: 8, big_endian }, SampleFormat::Float64),
        (false, 1..=4) => {
            let format = match desc.bits {
                1..=8 => SampleFormat::Int8,
                9..=16 => SampleFormat::Int16,
                17..=24 => SampleFormat::Int24,
                _ => SampleFormat::Int32,
            };
            (PcmKind::Int { bytes: bytes as usize, big_endian, unsigned: false }, format)
        }
        _ => return None,
    })
}

/// The packets a `pakt` chunk lists in the `len` bytes of audio at `start`. Those cut off by the end of the file are
/// left out.
fn packets(desc: &Description, cookie: Vec<u8>, table: &[u8], start: u64, len: u64) -> Option<Packets> {
    let (codec, extradata) = match &desc.format {
        b"aac " => (CodecId::Aac, audio_specific_config(&cookie)?),
        b"alac" => (CodecId::Alac, cookie),
        b".mp1" => (CodecId::Mp1, Vec::new()),
        b".mp2" => (CodecId::Mp2, Vec::new()),
        b".mp3" => (CodecId::Mp3, Vec::new()),
        _ => return None,
    };
    let count = be_u64(table, 0)?;
    let (mut at, mut offset) = (24usize, 0u64);
    // A field that `desc` gives as 0 differs from packet to packet, and the table lists it.
    let mut field = |fixed: u32| {
        if fixed != 0 {
            return Some(u64::from(fixed));
        }
        let (value, bytes) = varint(table, at)?;
        at += bytes;
        Some(value)
    };
    let mut packets = Vec::new();
    for _ in 0..count {
        let Some((bytes, frames)) = field(desc.bytes_per_packet).and_then(|bytes| Some((bytes, field(desc.frames_per_packet)?))) else { break };
        let end = offset.checked_add(bytes)?;
        if end > len {
            break;
        }
        packets.push((start + offset, u32::try_from(bytes).ok()?, u32::try_from(frames).ok()?));
        // Packets of no bytes would let a small file claim any number of them.
        if bytes == 0 {
            return None;
        }
        offset = end;
    }
    let trimmed = |at: usize| Some(u64::from(be_u32(table, at)?.cast_signed().max(0).unsigned_abs()));
    let valid = be_u64(table, 8)?.cast_signed().max(0).unsigned_abs();
    Some(Packets { codec, extradata, packets, priming: trimmed(16)?, remainder: trimmed(20)?, valid })
}

/// The AudioSpecificConfig in the elementary stream descriptor (ISO/IEC 14496-1 §7.2.6.5) that is AAC's magic cookie.
fn audio_specific_config(cookie: &[u8]) -> Option<Vec<u8>> {
    /// The body of the descriptor `tag` at the start of `b`, and what follows it.
    fn descriptor(b: &[u8], tag: u8) -> Option<&[u8]> {
        let mut rest = b.strip_prefix(&[tag])?;
        let mut len = 0usize;
        for _ in 0..4 {
            let (&x, after) = rest.split_first()?;
            (len, rest) = (len << 7 | usize::from(x & 0x7F), after);
            if x & 0x80 == 0 {
                break;
            }
        }
        rest.get(..len.min(rest.len()))
    }
    let es = descriptor(cookie, 3)?;
    let flags = *es.get(2)?;
    let mut at = 3 + if flags & 0x80 != 0 { 2 } else { 0 };
    if flags & 0x40 != 0 {
        at += 1 + usize::from(*es.get(at)?);
    }
    at += if flags & 0x20 != 0 { 2 } else { 0 };
    // The object type, stream type, buffer size and bit rates of a DecoderConfigDescriptor come before its
    // DecoderSpecificInfo.
    let config = descriptor(es.get(at..)?, 4)?.get(13..)?;
    descriptor(config, 5).filter(|asc| !asc.is_empty()).map(<[u8]>::to_vec)
}

/// The speakers of a `chan` chunk as a WAV mask, or 0 when they are not in WAV order or have no speaker there. The
/// bitmap has the same bits as the mask.
fn speakers(chan: &[u8]) -> u32 {
    let (Some(tag), Some(bitmap), Some(count)) = (be_u32(chan, 0), be_u32(chan, 4), be_u32(chan, 8)) else { return 0 };
    match (tag >> 16, tag & 0xFFFF) {
        // A list of labels.
        (0, 0) => {
            let labels = chan.get(12..).unwrap_or_default().as_chunks::<20>().0;
            labels.iter().take(count as usize).map(|l| label(l)).try_fold(0, ordered).unwrap_or(0)
        }
        (1, 0) => bitmap,
        (100, 1) => 0x4,        // C
        (101 | 102, 2) => 0x3,  // L R
        (108 | 132, 4) => 0x33, // L R Ls Rs
        (113, 3) => 0x7,        // L R C
        (115, 4) => 0x107,      // L R C Cs
        (117, 5) => 0x37,       // L R C Ls Rs
        (121, 6) => 0x3F,       // L R C LFE Ls Rs
        (125, 7) => 0x13F,      // L R C LFE Ls Rs Cs
        (126, 8) => 0xFF,       // L R C LFE Ls Rs Lc Rc
        (131, 3) => 0x103,      // L R Cs
        (133, 3) => 0xB,        // L R LFE
        (134, 4) => 0x10B,      // L R LFE Cs
        (135, 5) => 0x3B,       // L R LFE Ls Rs
        (136, 4) => 0xF,        // L R C LFE
        (137, 5) => 0x10F,      // L R C LFE Cs
        _ => 0,
    }
}

/// The mask bit of a channel description's label: labels 1 to 18 are the mask's speakers in order, and 42 is mono.
fn label(description: &[u8]) -> Option<u32> {
    match be_u32(description, 0)? {
        n @ 1..=18 => Some(1 << (n - 1)),
        42 => Some(0x4),
        _ => None,
    }
}

/// `mask` and the speaker of the next channel, unless it comes before those in the mask.
fn ordered(mask: u32, speaker: Option<u32>) -> Option<u32> {
    speaker.filter(|&bit| bit > mask).map(|bit| mask | bit)
}

/// A variable-length integer at `at`, seven bits a byte with the highest first, and its length in bytes.
pub(super) fn varint(b: &[u8], at: usize) -> Option<(u64, usize)> {
    let mut v = 0u64;
    for i in 0..9 {
        let x = *b.get(at + i)?;
        v |= u64::from(x & 0x7f);
        if x & 0x80 == 0 {
            return Some((v, i + 1));
        }
        v <<= 7;
    }
    None
}
