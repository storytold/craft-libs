//! Native WAV / BWF / RF64 reader (RIFF chunk layout per the Microsoft multimedia
//! specification, `bext` per EBU Tech 3285, `ds64` per EBU Tech 3306).

use super::source::Src;
use crate::pcm::{PcmKind, le_u16, le_u32, le_u64, tag};
use crate::wav::{AMBISONIC_TAIL, GUID_TAIL, WAVE_FORMAT_EXTENSIBLE, WAVE_FORMAT_IEEE_FLOAT, WAVE_FORMAT_IMA_ADPCM, WAVE_FORMAT_PCM};
use crate::{AudioError, AudioInfo, BwfInfo, ChannelLayout, CodecId, Container, Result, SampleFormat};

/// Parsed WAV layout (no sample data decoded yet).
pub(crate) struct WavLayout {
    pub info: AudioInfo,
    pub kind: PcmKind,
    pub data_start: u64,
    pub data_len: u64,
}

/// Parsed IMA ADPCM WAV layout (no sample data decoded yet).
#[cfg(feature = "adpcm")]
pub(crate) struct WavAdpcmLayout {
    pub info: AudioInfo,
    pub data_start: u64,
    pub data_len: u64,
    pub block_align: usize,
}

/// Outcome of parsing a WAV header.
pub(crate) enum WavParse {
    /// A PCM / float layout we decode natively.
    Native(WavLayout),
    /// An IMA ADPCM layout we decode natively.
    #[cfg(feature = "adpcm")]
    ImaAdpcm(WavAdpcmLayout),
    /// A valid WAV whose codec we hand to symphonia (ADPCM, A-law, ...).
    #[cfg_attr(not(feature = "symphonia"), allow(dead_code))]
    Foreign { bwf: Option<BwfInfo> },
}

struct Fmt {
    tag: u16,
    channels: u16,
    sample_rate: u32,
    block_align: u16,
    bits: u16,
    valid_bits: u16,
    /// IMA ADPCM's `wSamplesPerBlock` fmt extension.
    samples_per_block: Option<u16>,
    /// `dwChannelMask` of a WAVE_FORMAT_EXTENSIBLE header.
    mask: Option<u32>,
    ambisonic: bool,
}

impl Fmt {
    /// The speaker layout: the extensible mask when there is one (0 or a mask naming another
    /// number of speakers leaves the channels unordered), unordered for Ambisonics, else the
    /// usual layout for the channel count.
    fn layout(&self) -> ChannelLayout {
        let channels = usize::from(self.channels);
        match self.mask {
            _ if self.ambisonic => ChannelLayout::unordered(crate::layout::count(channels)),
            Some(mask) => ChannelLayout::from_mask_and_channels(mask, crate::layout::count(channels)),
            None => ChannelLayout::default_for(crate::layout::count(channels)),
        }
    }
}

fn parse_fmt(c: &[u8]) -> Result<Fmt> {
    let short = || AudioError::Malformed("fmt chunk too short".into());
    let mut fmt = Fmt {
        tag: le_u16(c, 0).ok_or_else(short)?,
        channels: le_u16(c, 2).ok_or_else(short)?,
        sample_rate: le_u32(c, 4).ok_or_else(short)?,
        block_align: le_u16(c, 12).ok_or_else(short)?,
        bits: le_u16(c, 14).unwrap_or(0),
        valid_bits: 0,
        samples_per_block: None,
        mask: None,
        ambisonic: false,
    };
    fmt.valid_bits = fmt.bits;
    if fmt.tag == WAVE_FORMAT_EXTENSIBLE {
        // cbSize(2) validBits(2) channelMask(4) subFormat GUID(16)
        let (Some(cb_size), Some(valid), Some(sub)) = (le_u16(c, 16), le_u16(c, 18), le_u16(c, 24)) else {
            return Err(AudioError::Malformed("WAVE_FORMAT_EXTENSIBLE fmt chunk too short".into()));
        };
        let Some(tail) = c.get(26..40) else {
            return Err(AudioError::Malformed("WAVE_FORMAT_EXTENSIBLE fmt chunk too short".into()));
        };
        if cb_size < 22 {
            return Err(AudioError::Malformed("WAVE_FORMAT_EXTENSIBLE cbSize is below 22".into()));
        }
        if valid > fmt.bits {
            return Err(AudioError::Malformed("WAVE_FORMAT_EXTENSIBLE valid bits exceed the container size".into()));
        }
        if valid != 0 {
            fmt.valid_bits = valid;
        }
        // A subtype outside the KSDATAFORMAT_SUBTYPE_* family is not PCM/float, whatever its first two bytes say:
        // keep the extensible tag so the file goes to the foreign decoder.
        if tail == GUID_TAIL || tail == AMBISONIC_TAIL {
            fmt.tag = sub;
        }
        fmt.mask = le_u32(c, 20);
        fmt.ambisonic = tail == AMBISONIC_TAIL;
    }
    if fmt.tag == WAVE_FORMAT_IMA_ADPCM && le_u16(c, 0) == Some(WAVE_FORMAT_IMA_ADPCM) && le_u16(c, 16) == Some(2) {
        fmt.samples_per_block = le_u16(c, 18);
    }
    Ok(fmt)
}

/// Read a NUL-padded ASCII field.
fn fixed_str(b: &[u8]) -> String {
    let end = b.iter().position(|&c| c == 0).unwrap_or(b.len());
    String::from_utf8_lossy(b.get(..end).unwrap_or_default()).trim_end().to_string()
}

fn parse_bext(c: &[u8]) -> Option<BwfInfo> {
    if c.len() < 346 {
        return None;
    }
    let lo = u64::from(le_u32(c, 338)?);
    let hi = u64::from(le_u32(c, 342)?);
    Some(BwfInfo {
        umid: le_u16(c, 346).filter(|&version| version >= 1).and_then(|_| {
            let identifier: [u8; 32] = c.get(348..380)?.try_into().ok()?;
            let source_pack = c.get(380..412)?.try_into().ok()?;
            (identifier.starts_with(&[6, 10, 43, 52]) && matches!(identifier[12], 0x13 | 0x33))
                .then(|| Box::new(crate::BwfUmid { identifier, source_pack }))
        }),
        description: fixed_str(c.get(0..256)?),
        originator: fixed_str(c.get(256..288)?),
        originator_reference: fixed_str(c.get(288..320)?),
        origination_date: fixed_str(c.get(320..330)?),
        origination_time: fixed_str(c.get(330..338)?),
        time_reference: (hi << 32) | lo,
    })
}

/// Cap optional metadata independently of audio length, including on range-backed sources.
const IXML_MAX: usize = 1 << 20;

/// iXML's BEXT mirror is a fallback only: a real `bext` always wins, including timestamp zero.
/// Read the two unsigned 32-bit words, not arbitrary text that merely contains their tag names.
fn ixml_time_reference(bytes: &[u8]) -> Option<u64> {
    let options = craft_xml::Options {
        doctype: craft_xml::Doctype::Reject,
        ..craft_xml::Options::default().strict().with_limits(craft_xml::Limits {
            max_input: IXML_MAX,
            max_depth: 32,
            max_nodes: 8192,
            max_attrs: 64,
            max_attrs_total: 8192,
            ..craft_xml::Limits::default()
        })
    };
    let root = options.parse(bytes).ok()?;
    if root.name != "BWFXML" {
        return None;
    }
    let mut bexts = root.children("BEXT");
    let bext = bexts.next()?;
    if bexts.next().is_some() {
        return None;
    }
    let word = |name: &str| -> Option<Option<u32>> {
        let mut fields = bext.children(name);
        let Some(field) = fields.next() else { return Some(None) };
        if fields.next().is_some() || field.children.iter().any(|n| matches!(n, craft_xml::Node::El(_))) {
            return None;
        }
        let text = field.text();
        let text = text.trim();
        if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        Some(Some(text.parse().ok()?))
    };
    let low = word("BWF_TIME_REFERENCE_LOW")??;
    let high = word("BWF_TIME_REFERENCE_HIGH")?.unwrap_or(0);
    Some((u64::from(high) << 32) | u64::from(low))
}

/// Refuse the WAVE file at `at`, which symphonia reads (A-law, ADPCM, ...), if an INFO entry
/// claims more bytes than the file holds: symphonia allocates each entry's length. Chunks are
/// walked where symphonia reads them: after the bytes a chunk's parser used, not its length.
#[cfg(feature = "symphonia")]
pub(crate) fn check_info(b: &[u8], at: usize) -> Result<()> {
    if tag(b, at + 8) != Some(*b"WAVE") {
        return Ok(());
    }
    let mut pos = at + 12;
    while let Some(id) = tag(b, pos) {
        let Some(len) = le_u32(b, pos + 4).map(|n| n as usize) else { break };
        let (body, pad) = (pos + 8, len & 1);
        let used = match &id {
            b"data" => break,
            b"fmt " => fmt_used(b, body, len),
            b"LIST" if len < 4 => break,
            b"LIST" => {
                let entries = if tag(b, body) == Some(*b"INFO") { info_entries(b, body + 4, len - 4)? } else { 0 };
                // The list pads itself, then the chunk is padded again.
                4 + entries.max(len - 4) + pad
            }
            _ => len,
        };
        pos = body.saturating_add(used).saturating_add(pad);
    }
    Ok(())
}

/// The bytes symphonia reads of a `fmt ` chunk: some formats' parsers go by their own extra size.
#[cfg(feature = "symphonia")]
fn fmt_used(b: &[u8], body: usize, len: usize) -> usize {
    match le_u16(b, body) {
        Some(2 | 6 | 7 | 0x11) => le_u16(b, body + 16).map_or(len, |extra| 18 + usize::from(extra)),
        Some(0xfffe) => 40,
        _ => len,
    }
}

/// Check the INFO entries in the `len` bytes from `start`; returns the bytes symphonia reads of
/// them, with the pad it reads after an odd entry.
#[cfg(feature = "symphonia")]
fn info_entries(b: &[u8], start: usize, len: usize) -> Result<usize> {
    let mut used = 0;
    while used + 8 <= len {
        let Some(n) = le_u32(b, start + used + 4).map(|n| n as usize) else { break };
        if n > b.len().saturating_sub(start + used + 8) {
            return Err(AudioError::Malformed("a WAV INFO entry is larger than the file".into()));
        }
        used += 8 + n;
        used += used & 1;
    }
    Ok(used)
}

/// True when the bytes start like a RIFF/RF64/BW64 WAVE file.
pub(crate) fn is_wav(b: &[u8]) -> bool {
    matches!(tag(b, 0), Some(t) if &t == b"RIFF" || &t == b"RF64" || &t == b"BW64") && tag(b, 8).is_some_and(|t| &t == b"WAVE")
}

/// True when everything from `from` to the end of the file is whole RIFF chunks (four printable
/// ASCII id bytes, a size that fits, the pad byte after an odd size; the last chunk's pad may be
/// missing): the metadata of a finished file, not samples.
fn only_chunks_follow(src: &Src<'_>, from: u64) -> bool {
    let total = src.size();
    let mut pos = from;
    while pos < total {
        let (Some(id), Some(size)) = (src.tag(pos), src.le_u32(pos + 4)) else { return false };
        if !id.iter().all(|c| (0x20..0x7f).contains(c)) {
            return false;
        }
        let size = u64::from(size);
        let end = pos + 8 + size;
        if end > total {
            return false;
        }
        let next = end + (size & 1);
        if end == total || next == total {
            return true;
        }
        pos = next;
    }
    false
}

/// A `data` chunk header as found in the file, for [`data_chunk_len`].
struct DataChunk {
    body: u64,
    size32: u32,
    is_rf64: bool,
    remaining: u64,
    declared: u64,
}

/// Ids of the chunks that commonly follow a `data` chunk: metadata a writer appends after the
/// samples, sometimes without correcting the RIFF size.
const TRAILING_IDS: [&[u8; 4]; 12] = [b"LIST", b"fact", b"id3 ", b"ID3 ", b"cue ", b"JUNK", b"PEAK", b"bext", b"smpl", b"iXML", b"inst", b"PAD "];

/// Bytes of audio a `data` chunk holds: leniently, whatever is present when the size is wrong or
/// the recording was never finalised.
///
/// A size of 0 is an empty chunk when only whole chunks follow it and either the RIFF size is the
/// file's or the first of them has an id that follows audio (#2123: a `LIST` chunk appended after
/// the RIFF size was written). Otherwise it is a recording that was never finalised, and what
/// follows is audio: the bytes of PCM can spell any id, but rarely whole chunks to the end.
fn data_chunk_len(src: &Src<'_>, c: DataChunk) -> u64 {
    if c.size32 != 0 || c.is_rf64 {
        return c.declared.min(c.remaining);
    }
    let finished = u64::from(src.le_u32(4).unwrap_or(0)) + 8 == src.size();
    let metadata_follows = src.tag(c.body).is_some_and(|id| TRAILING_IDS.contains(&&id));
    let empty = (finished || metadata_follows) && only_chunks_follow(src, c.body);
    if empty { 0 } else { c.remaining }
}

/// Frames per channel in one IMA WAV packet of `len` bytes (`block_align` when full).
#[cfg(feature = "adpcm")]
pub(crate) fn ima_wav_packet_frames(len: usize, block_align: usize, channels: usize) -> usize {
    let Some(per) = crate::adpcm::ima::samples_per_block(block_align, channels) else { return 0 };
    if len >= block_align {
        return per;
    }
    let group = 4 * channels;
    let whole = len.saturating_sub(group) / group * group;
    if whole == 0 {
        return 0;
    }
    crate::adpcm::ima::samples_per_block(group + whole, channels).unwrap_or(0)
}

/// Frames per channel in `len` bytes of IMA WAV blocks.
#[cfg(feature = "adpcm")]
pub(crate) fn ima_wav_frames(len: u64, block_align: usize, channels: usize) -> u64 {
    let Some(per) = crate::adpcm::ima::samples_per_block(block_align, channels) else { return 0 };
    let align = block_align as u64;
    if align == 0 {
        return 0;
    }
    let full = len / align;
    let rest = usize::try_from(len % align).unwrap_or(0);
    full.saturating_mul(per as u64).saturating_add(ima_wav_packet_frames(rest, block_align, channels) as u64)
}

/// The sample layout of a `fmt` chunk, `None` for a format we do not read natively.
fn pcm_layout(fmt: &Fmt) -> Result<Option<(PcmKind, SampleFormat)>> {
    Ok(Some(match (fmt.tag, fmt.bits) {
        (WAVE_FORMAT_PCM, bits @ 1..=32) => {
            let bytes = usize::from(bits.div_ceil(8));
            let sf = match fmt.valid_bits.min(bits) {
                0..=8 => SampleFormat::Int8,
                9..=16 => SampleFormat::Int16,
                17..=24 => SampleFormat::Int24,
                _ => SampleFormat::Int32,
            };
            (PcmKind::Int { bytes, big_endian: false, unsigned: bytes == 1 }, sf)
        }
        (WAVE_FORMAT_IEEE_FLOAT, 32) => (PcmKind::Float { bytes: 4, big_endian: false }, SampleFormat::Float32),
        (WAVE_FORMAT_IEEE_FLOAT, 64) => (PcmKind::Float { bytes: 8, big_endian: false }, SampleFormat::Float64),
        (WAVE_FORMAT_PCM | WAVE_FORMAT_IEEE_FLOAT, bits) => {
            return Err(AudioError::Unsupported(format!("WAV format {} with {bits} bits per sample", fmt.tag)));
        }
        _ => return Ok(None),
    }))
}

/// Parse a WAV file's chunks: its format, `bext` metadata and where its samples are. Only chunk
/// headers, small `fmt `, `bext` and `ds64` bodies, and at most one 1 MiB iXML document are read.
pub(crate) fn parse(src: &Src<'_>) -> Result<WavParse> {
    if !is_wav(&src.bytes_upto(0, 12)) {
        return Err(AudioError::Malformed("not a RIFF/RF64 WAVE file".into()));
    }
    let total = src.size();
    let is_rf64 = src.tag(0).is_some_and(|t| &t != b"RIFF");
    let mut ds64_data: Option<u64> = None;
    let mut fmt: Option<Fmt> = None;
    let mut bwf: Option<BwfInfo> = None;
    let mut ixml_time = None;
    let mut ixml_seen = false;
    let mut fact_frames: Option<u64> = None;
    let mut data: Option<(u64, u64)> = None;

    let mut pos: u64 = 12;
    // Bound the number of chunks we look at so a file of tiny chunks can't spin forever.
    let mut chunks = 0usize;
    while let (Some(id), Some(size32)) = (src.tag(pos), src.le_u32(pos + 4)) {
        chunks += 1;
        if chunks > 100_000 {
            break;
        }
        let body = pos + 8;
        let remaining = total.saturating_sub(body);
        let mut declared = u64::from(size32);
        if &id == b"data" && is_rf64 && size32 == u32::MAX {
            declared = ds64_data.unwrap_or(remaining);
        }
        if &id == b"data" {
            // Lenient: a truncated recording (or a streaming writer's 0 / 0xFFFFFFFF size) still
            // yields whatever audio is actually present.
            // A size of 0 in a file whose RIFF size is right and that has only chunks after it is an
            // empty data chunk followed by metadata (LIST, bext, …); otherwise it is a recording
            // that was never finalised, and what follows is audio.
            // Only the first data chunk is used, so its length is worked out once: deciding whether
            // an empty one is followed by chunks alone walks the rest of the file.
            if data.is_none() {
                data = Some((body, data_chunk_len(src, DataChunk { body, size32, is_rf64, remaining, declared })));
            }
            if declared > remaining {
                break;
            }
        } else {
            if declared > remaining {
                // A truncated non-audio chunk at the end of the file: stop scanning.
                break;
            }
            // The fields read from these chunks lie in their first bytes.
            let small = |n: u64| src.bytes(body, usize::try_from(declared.min(n)).unwrap_or(0)).unwrap_or_default();
            match &id {
                b"fmt " => fmt = Some(parse_fmt(&small(256))?),
                b"bext" => {
                    if let Some(info) = parse_bext(&small(4096)) {
                        bwf = Some(info);
                    }
                }
                b"iXML" if !ixml_seen => {
                    // Inspect at most one bounded document, not 100,000 individually bounded trees.
                    ixml_seen = true;
                    if declared <= IXML_MAX as u64 {
                        ixml_time = ixml_time_reference(&small(IXML_MAX as u64));
                    }
                }
                // The sizes come from the first `ds64` chunk that holds them.
                b"ds64" if ds64_data.is_none() => ds64_data = le_u64(&small(64), 8),
                // A compressed stream's `fact` chunk is its presented frames per channel.
                b"fact" if fact_frames.is_none() => fact_frames = le_u32(&small(4), 0).map(u64::from),
                _ => {}
            }
        }
        let Some(next) = body.checked_add(declared).and_then(|p| p.checked_add(declared & 1)) else { break };
        pos = next;
    }

    if bwf.is_none() {
        bwf = ixml_time.map(|time_reference| BwfInfo { time_reference, ..BwfInfo::default() });
    }
    let fmt = fmt.ok_or_else(|| AudioError::Malformed("WAV has no fmt chunk".into()))?;
    if fmt.channels == 0 {
        return Err(AudioError::Malformed("WAV declares zero channels".into()));
    }
    if fmt.sample_rate == 0 {
        return Err(AudioError::Malformed("WAV declares a zero sample rate".into()));
    }
    let channels = usize::from(fmt.channels);
    #[cfg(feature = "adpcm")]
    if fmt.tag == WAVE_FORMAT_IMA_ADPCM {
        let valid = fmt.samples_per_block.and_then(|declared| {
            crate::adpcm::ima::samples_per_block(usize::from(fmt.block_align), channels).filter(|&per| per == usize::from(declared))
        });
        if valid.is_some() {
            let (data_start, data_len) = data.ok_or_else(|| AudioError::Malformed("WAV has no data chunk".into()))?;
            let coded = ima_wav_frames(data_len, usize::from(fmt.block_align), channels);
            let frames = fact_frames.map_or(coded, |fact| fact.min(coded));
            return Ok(WavParse::ImaAdpcm(WavAdpcmLayout {
                info: AudioInfo::new(Container::Wav, CodecId::Adpcm, SampleFormat::Compressed, fmt.sample_rate, fmt.layout(), frames),
                data_start,
                data_len,
                block_align: usize::from(fmt.block_align),
            }));
        }
    }
    let _ = fact_frames;
    let Some((kind, sample_format)) = pcm_layout(&fmt)? else { return Ok(WavParse::Foreign { bwf }) };
    let block = kind.bytes().checked_mul(channels).ok_or_else(|| AudioError::Malformed("block size overflow".into()))?;
    if usize::from(fmt.block_align) != block {
        log::debug!("WAV block_align {} disagrees with computed {block}; using computed", fmt.block_align);
    }
    let (data_start, data_len) = data.ok_or_else(|| AudioError::Malformed("WAV has no data chunk".into()))?;
    let frames = data_len / block as u64;
    Ok(WavParse::Native(WavLayout {
        info: AudioInfo { bwf, ..AudioInfo::new(Container::Wav, CodecId::Pcm, sample_format, fmt.sample_rate, fmt.layout(), frames) },
        kind,
        data_start,
        data_len,
    }))
}
