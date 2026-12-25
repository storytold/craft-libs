//! Range-backed PCM WAVE reader and canonical 16-bit writer.
//!
//! Reads chunk headers and only the requested sample range; it never loads a whole file.
//! [`probe_header`](crate::wav_range::probe_header) reads the header alone, for a caller that only checks a file.

use crate::{AudioError, Result};
use craft_media::ByteSource;

/// Whether a prefix identifies a RIFF or RF64 WAVE file.
pub fn sniff(b: &[u8]) -> bool {
    b.len() >= 12 && (&b[0..4] == b"RIFF" || &b[0..4] == b"RF64") && &b[8..12] == b"WAVE"
}

const MAX_CHUNKS: usize = 1 << 16;
const IXML_MAX: u64 = 1 << 20;

/// One entry of an iXML `TRACK_LIST`: a track a production recorder wrote into the file, with the
/// name it gave the microphone.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct IxmlTrack {
    /// `CHANNEL_INDEX`: the recorder's own track number, from 1.
    pub channel_index: Option<u16>,
    /// `INTERLEAVE_INDEX`: the channel of this file that carries the track, from 1.
    pub interleave_index: Option<u16>,
    /// `NAME`, trimmed; empty when the recorder gave none.
    pub name: String,
    /// `FUNCTION` (such as `MID`, `SIDE`, `LEFT`), trimmed; empty when absent.
    pub function: String,
}
/// Maximum sample data returned by a single range read.
pub const MAX_RANGE_BYTES: u64 = 4 << 20;

fn le16(b: &[u8], o: usize) -> u16 {
    b.get(o..o.saturating_add(2)).and_then(|s| s.try_into().ok()).map_or(0, u16::from_le_bytes)
}
fn le32(b: &[u8], o: usize) -> u32 {
    b.get(o..o.saturating_add(4)).and_then(|s| s.try_into().ok()).map_or(0, u32::from_le_bytes)
}
fn read_range<S: ByteSource + ?Sized>(source: &S, off: u64, len: usize) -> Result<Vec<u8>> {
    let mut bytes = vec![0; len];
    source.read_at(off, &mut bytes)?;
    Ok(bytes)
}

/// A PCM WAVE file held by an arbitrary random-access source.
pub struct WavRange<S> {
    source: S,
    /// Number of complete sample frames.
    pub frames: u64,
    /// Channel count.
    pub channels: u16,
    /// Sample rate in Hz.
    pub rate: u32,
    /// Container bits per sample.
    pub bits: u16,
    /// Whether samples are floating point.
    pub float: bool,
    /// BWF time reference in samples, from bext or iXML.
    pub time_reference: Option<u64>,
    /// The iXML `TRACK_LIST` entries, in document order; empty without iXML or a track list.
    pub ixml_tracks: Vec<IxmlTrack>,
    data_off: u64,
}

impl<S: ByteSource> WavRange<S> {
    /// Open with caller-selected bounds on channel count and sample rate.
    pub fn open(source: S, max_channels: u32, max_rate: u32) -> Result<Self> {
        let len = source.len();
        let mut pos: u64 = 12;
        let mut fmt = None;
        let mut data = None;
        let mut bext_tr = None;
        let mut ixml_tr = None;
        let (mut ixml_tracks, mut ixml_seen) = (Vec::new(), false);
        let mut ds64_data = None;
        for _ in 0..MAX_CHUNKS {
            let Some(body) = pos.checked_add(8).filter(|&b| b <= len) else { break };
            let mut hdr = [0u8; 8];
            source.read_at(pos, &mut hdr)?;
            let id = &hdr[0..4];
            let mut clen = u64::from(le32(&hdr, 4));
            let rest = len - body;
            if id == b"data" {
                if clen == 0xFFFF_FFFF {
                    clen = ds64_data.unwrap_or(rest);
                }
                clen = clen.min(rest);
            }
            if clen > rest {
                break;
            }
            match id {
                b"fmt " if clen >= 16 => {
                    let b = read_range(&source, body, clen.min(40) as usize)?;
                    let mut tag = le16(&b, 0);
                    if tag == 0xFFFE && clen >= 40 {
                        tag = le16(&b, 24);
                    }
                    fmt = Some((tag, le16(&b, 2), le32(&b, 4), le16(&b, 14)));
                }
                b"ds64" if clen >= 16 => {
                    let b = read_range(&source, body + 8, 8)?;
                    ds64_data = Some(u64::from(le32(&b, 0)) | u64::from(le32(&b, 4)) << 32);
                }
                b"data" => data = Some((body, clen)),
                b"bext" if clen >= 346 => {
                    let b = read_range(&source, body + 338, 8)?;
                    bext_tr = Some(u64::from(le32(&b, 0)) | u64::from(le32(&b, 4)) << 32);
                }
                b"iXML" => {
                    let b = read_range(&source, body, clen.min(IXML_MAX) as usize)?;
                    ixml_tr = ixml_time_reference(&b);
                    // Only the first iXML chunk names tracks, as the README says of the other reader.
                    if !std::mem::replace(&mut ixml_seen, true) {
                        // A longer document was cut short above: its names would come from part of it.
                        ixml_tracks = if clen <= IXML_MAX { ixml_track_list(&b) } else { Vec::new() };
                    }
                }
                _ => {}
            }
            pos = body.saturating_add(clen).saturating_add(clen & 1);
        }
        let (tag, channels, rate, bits) = fmt.ok_or_else(|| AudioError::Malformed("missing fmt chunk".into()))?;
        let (data_off, dlen) = data.ok_or_else(|| AudioError::Malformed("missing data chunk".into()))?;
        let float = tag == 3;
        if !(tag == 1 || float)
            || channels == 0
            || rate == 0
            || u32::from(channels) > max_channels
            || rate > max_rate
            || !matches!(bits, 8 | 16 | 24 | 32 | 64)
        {
            return Err(AudioError::Unsupported(format!("WAV format tag {tag}, {bits} bits")));
        }
        let frames = dlen / (u64::from(channels) * u64::from(bits / 8));
        Ok(Self { source, frames, channels, rate, bits, float, time_reference: bext_tr.or(ixml_tr), ixml_tracks, data_off })
    }
    /// The name the recorder gave the microphone on channel `ch` (from 0), from the iXML track
    /// list: the entry whose `INTERLEAVE_INDEX` is `ch + 1`, or, in a list that gives no
    /// interleave indices, the entry at position `ch`. `None` for a channel the file does not
    /// have, and when that entry is missing or its name is empty.
    pub fn channel_name(&self, ch: usize) -> Option<&str> {
        if ch >= usize::from(self.channels) {
            return None;
        }
        let by_index = self.ixml_tracks.iter().any(|t| t.interleave_index.is_some());
        let track = if by_index {
            self.ixml_tracks.iter().find(|t| t.interleave_index.is_some_and(|i| usize::from(i) == ch + 1))
        } else {
            self.ixml_tracks.get(ch)
        };
        track.map(|t| t.name.as_str()).filter(|n| !n.is_empty())
    }
    /// Bytes in one whole frame.
    pub fn frame_bytes(&self) -> usize {
        usize::from(self.channels) * usize::from(self.bits / 8)
    }
    /// Read the inclusive range of frames, capped to prevent unbounded allocation.
    pub fn read_frames(&self, first: u64, last: u64) -> Result<Vec<u8>> {
        if first > last || last >= self.frames {
            return Err(AudioError::Malformed("WAV frame range outside data".into()));
        }
        let n = (last - first + 1).saturating_mul(self.frame_bytes() as u64);
        if n > MAX_RANGE_BYTES {
            return Err(AudioError::TooLarge("WAV frame range".into()));
        }
        let off = self.data_off.saturating_add(first.saturating_mul(self.frame_bytes() as u64));
        read_range(&self.source, off, n as usize)
    }
    /// Decode a channel from a buffer returned by `read_frames`.
    pub fn sample(&self, block: &[u8], frame: usize, ch: usize) -> f32 {
        if ch >= usize::from(self.channels) {
            return 0.0;
        }
        let bps = usize::from(self.bits / 8);
        let Some(o) = frame.checked_mul(usize::from(self.channels)).and_then(|v| v.checked_add(ch)).and_then(|v| v.checked_mul(bps)) else {
            return 0.0;
        };
        let Some(b) = block.get(o..o.saturating_add(bps)) else { return 0.0 };
        match (self.bits, self.float, b) {
            (8, _, &[a]) => (a as f32 - 128.0) / 128.0,
            (16, _, &[a, b]) => i16::from_le_bytes([a, b]) as f32 / 32768.0,
            (24, _, &[a, b, c]) => (i32::from_le_bytes([0, a, b, c]) >> 8) as f32 / 8_388_608.0,
            (32, false, &[a, b, c, d]) => i32::from_le_bytes([a, b, c, d]) as f32 / 2_147_483_648.0,
            (32, true, &[a, b, c, d]) => f32::from_le_bytes([a, b, c, d]),
            (64, true, b) => f64::from_le_bytes(b.try_into().unwrap_or([0; 8])) as f32,
            _ => 0.0,
        }
    }
}

/// Most chunks [`probe_header`] walks before it gives up looking for `data`.
pub const MAX_HEADER_CHUNKS: usize = 4096;
/// `fmt ` bytes [`probe_header`] reads: the extensible layout ends with its sub-format at byte 40.
const FMT_READ: u64 = 40;
/// The integer PCM sub-format GUID of `WAVE_FORMAT_EXTENSIBLE` (KSDATAFORMAT_SUBTYPE_PCM), as stored.
pub const SUBTYPE_PCM: [u8; 16] = [1, 0, 0, 0, 0, 0, 0x10, 0, 0x80, 0, 0, 0xaa, 0, 0x38, 0x9b, 0x71];
/// The IEEE float sub-format GUID of `WAVE_FORMAT_EXTENSIBLE` (KSDATAFORMAT_SUBTYPE_IEEE_FLOAT), as stored.
pub const SUBTYPE_IEEE_FLOAT: [u8; 16] = [3, 0, 0, 0, 0, 0, 0x10, 0, 0x80, 0, 0, 0xaa, 0, 0x38, 0x9b, 0x71];

/// What [`probe_header_with`] refuses early.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct ProbeOptions {
    /// Refuse at the first `fmt ` chunk that is not integer PCM, without walking on to `data`.
    pub integer_pcm_only: bool,
}

impl ProbeOptions {
    /// Options that refuse any file that is not integer PCM as soon as its `fmt ` chunk says so.
    pub fn integer_pcm_only() -> Self {
        Self { integer_pcm_only: true }
    }
}

/// What a RIFF/WAVE header declares, from [`probe_header`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct WavHeader {
    /// `wFormatTag` as written: 1 integer PCM, 3 float, `0xFFFE` extensible, or any other tag.
    pub format_tag: u16,
    /// The extensible sub-format GUID, when the tag is `0xFFFE` and the chunk is long enough to hold it.
    pub sub_format: Option<[u8; 16]>,
    /// Channel count; never zero.
    pub channels: u16,
    /// Sample rate in Hz; never zero.
    pub rate: u32,
    /// Container bits per sample (`wBitsPerSample`). Never zero for uncompressed formats (see
    /// [`WavHeader::uncompressed`]); a compressed format with no fixed sample width, such as
    /// MPEG audio, may write zero.
    pub bits: u16,
    /// Integer PCM: tag 1, or extensible with the full [`SUBTYPE_PCM`] GUID. When `fmt ` repeats
    /// before `data`, the fields above come from the last one and this holds only if every one was
    /// integer PCM.
    pub integer_pcm: bool,
    /// Byte offset of the first sample.
    pub data_offset: u64,
    /// Data length the chunk header declares; in a truncated file it runs past the end.
    pub data_len: u64,
    /// Data bytes the source actually holds: `data_len` cut at the end of the source.
    pub data_in_file: u64,
}

impl WavHeader {
    /// Uncompressed samples in the current (last) `fmt `: integer PCM (tag 1, or extensible with
    /// [`SUBTYPE_PCM`]) or float (tag 3, or extensible with [`SUBTYPE_IEEE_FLOAT`]). Only these have
    /// a fixed number of bytes per frame. Unlike [`WavHeader::integer_pcm`], an earlier `fmt ` does
    /// not count.
    pub fn uncompressed(&self) -> bool {
        matches!(self.format_tag, 1 | 3) || matches!(self.sub_format, Some(SUBTYPE_PCM | SUBTYPE_IEEE_FLOAT))
    }
    /// Bytes per frame of uncompressed samples: channels times whole bytes per sample (12-bit
    /// samples take 2 bytes). `None` for block-compressed formats such as ADPCM.
    pub fn frame_bytes(&self) -> Option<u64> {
        self.uncompressed().then(|| u64::from(self.channels) * u64::from(self.bits.div_ceil(8)))
    }
    /// Whole frames in the declared data length. `None` for block-compressed formats such as
    /// ADPCM, whose frame count the header alone does not give.
    pub fn frames(&self) -> Option<u64> {
        self.data_len.checked_div(self.frame_bytes()?)
    }
}

/// Read a RIFF/WAVE header without loading sample data: the 12-byte file header, chunk headers up
/// to the first `data` chunk, and at most 40 bytes of each `fmt ` chunk.
///
/// Accepts any format tag and reports [`WavHeader::integer_pcm`]; the caller decides what it
/// plays. Chunks are padded to even sizes.
///
/// # Errors
///
/// - [`AudioError::Unsupported`]: a 12-byte header other than `RIFF`…`WAVE`, so RF64 and RIFX
///   (use [`WavRange`] for RF64). With [`probe_header_with`], also a format the [`ProbeOptions`]
///   refuse; [`probe_header`] uses the defaults, which refuse none.
/// - [`AudioError::Malformed`]: a source shorter than 12 bytes, a `fmt ` chunk shorter than 16
///   bytes or running past the end of the source (reported as truncated), `data` before any
///   `fmt `, a zero channel count or rate, a zero sample size in an uncompressed format (see
///   [`WavHeader::uncompressed`]; compressed formats may write zero), and no `data` within
///   [`MAX_HEADER_CHUNKS`] chunks.
/// - [`AudioError::Io`]: reading `source` failed; it wraps the source's own error.
///
/// A `data` chunk running past the end is reported, not refused: compare
/// [`WavHeader::data_in_file`] with [`WavHeader::data_len`].
pub fn probe_header<S: ByteSource + ?Sized>(source: &S) -> Result<WavHeader> {
    probe_header_with(source, ProbeOptions::default())
}

/// [`probe_header`], with [`ProbeOptions`] to refuse some files before reaching `data`.
pub fn probe_header_with<S: ByteSource + ?Sized>(source: &S, options: ProbeOptions) -> Result<WavHeader> {
    let len = source.len();
    if len < 12 {
        return Err(AudioError::Malformed("not a RIFF/WAVE file".into()));
    }
    let mut head = [0u8; 12];
    source.read_at(0, &mut head)?;
    if &head[..4] != b"RIFF" || &head[8..] != b"WAVE" {
        return Err(AudioError::Unsupported("only RIFF/WAVE headers are probed".into()));
    }
    let mut pos: u64 = 12;
    let mut fmt: Option<WavHeader> = None;
    let mut integer_pcm = true;
    for _ in 0..MAX_HEADER_CHUNKS {
        let Some(body) = pos.checked_add(8).filter(|&b| b <= len) else { break };
        let mut hdr = [0u8; 8];
        source.read_at(pos, &mut hdr)?;
        let size = u64::from(le32(&hdr, 4));
        match &hdr[0..4] {
            b"fmt " => {
                if size < 16 || size > len - body {
                    return Err(AudioError::Malformed("truncated WAV fmt chunk".into()));
                }
                let b = read_range(source, body, size.min(FMT_READ) as usize)?;
                let tag = le16(&b, 0);
                let sub_format = b.get(24..40).and_then(|s| <[u8; 16]>::try_from(s).ok()).filter(|_| tag == 0xFFFE);
                integer_pcm &= tag == 1 || sub_format == Some(SUBTYPE_PCM);
                if options.integer_pcm_only && !integer_pcm {
                    return Err(AudioError::Unsupported(format!("WAV format tag {tag} is not integer PCM")));
                }
                let (channels, rate, bits) = (le16(&b, 2), le32(&b, 4), le16(&b, 14));
                fmt =
                    Some(WavHeader { format_tag: tag, sub_format, channels, rate, bits, integer_pcm, data_offset: 0, data_len: 0, data_in_file: 0 });
            }
            b"data" => {
                let f = fmt.ok_or_else(|| AudioError::Malformed("WAV data before fmt chunk".into()))?;
                // compressed formats without a fixed sample width may declare zero bits
                if f.channels == 0 || f.rate == 0 || (f.bits == 0 && f.uncompressed()) {
                    return Err(AudioError::Malformed("invalid WAV format".into()));
                }
                return Ok(WavHeader { integer_pcm, data_offset: body, data_len: size, data_in_file: size.min(len - body), ..f });
            }
            _ => {}
        }
        pos = body.saturating_add(size).saturating_add(size & 1);
    }
    Err(AudioError::Malformed("WAV data chunk not found".into()))
}

fn ixml_time_reference(x: &[u8]) -> Option<u64> {
    let text = String::from_utf8_lossy(x);
    let field = |tag: &str| -> Option<u64> {
        let open = format!("<{tag}>");
        let a = text.find(&open)? + open.len();
        let b = a + text[a..].find('<')?;
        text[a..b].trim().parse().ok()
    };
    let low = field("BWF_TIME_REFERENCE_LOW")?;
    Some(low | field("BWF_TIME_REFERENCE_HIGH").unwrap_or(0) << 32)
}

/// The `TRACK` entries of a `BWFXML` document's `TRACK_LIST`, parsed as XML within the same bounds
/// as the reader's other iXML: no doctype, a 1 MiB document, limited depth and nodes. A document
/// that fails to parse, or has no track list, gives none. An index that is not a plain positive
/// number is left out.
fn ixml_track_list(x: &[u8]) -> Vec<IxmlTrack> {
    let options = craft_xml::Options {
        doctype: craft_xml::Doctype::Reject,
        ..craft_xml::Options::default().strict().with_limits(craft_xml::Limits {
            max_input: IXML_MAX as usize,
            max_depth: 32,
            max_nodes: 8192,
            max_attrs: 64,
            max_attrs_total: 8192,
            ..craft_xml::Limits::default()
        })
    };
    // Zero bytes at the end, or a letter in another 8-bit encoding, must not cost the other names.
    // UTF-16 is transcoded first; that can make the text up to 1.5 times the chunk, which `IXML_MAX` already bounds.
    let lenient = || {
        let text = String::from_utf8_lossy(&craft_xml::to_utf8(x)).trim_end_matches('\0').to_owned();
        let mut wider = options;
        wider.limits.max_input = wider.limits.max_input.max(text.len());
        wider.parse(text.as_bytes())
    };
    let Ok(root) = options.parse(x).or_else(|_| lenient()) else { return Vec::new() };
    if root.name != "BWFXML" {
        return Vec::new();
    }
    let Some(list) = root.child("TRACK_LIST") else { return Vec::new() };
    let text = |t: &craft_xml::El, name: &str| t.child_text(name).map(|s| s.trim().to_owned()).unwrap_or_default();
    let index = |t: &craft_xml::El, name: &str| {
        // An index holding an element is not a plain number, whatever text its parts join to.
        if t.child(name).is_some_and(|e| e.children.iter().any(|n| matches!(n, craft_xml::Node::El(_)))) {
            return None;
        }
        let s = text(t, name);
        if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        s.parse::<u16>().ok().filter(|&i| i > 0)
    };
    list.children("TRACK")
        .map(|t| IxmlTrack {
            channel_index: index(t, "CHANNEL_INDEX"),
            interleave_index: index(t, "INTERLEAVE_INDEX"),
            name: text(t, "NAME"),
            function: text(t, "FUNCTION"),
        })
        .collect()
}

/// Write interleaved samples as 16-bit PCM WAVE, using symmetric 32767 scaling.
#[cfg(feature = "pcm-encode")]
pub fn write_wav16(samples: &[f32], channels: u16, rate: u32) -> Vec<u8> {
    let data_len = samples.len().saturating_mul(2);
    let mut v = crate::pcm_wav_header(u32::try_from(data_len).unwrap_or(u32::MAX), channels, rate, 16);
    v.reserve(data_len);
    for s in samples {
        v.extend_from_slice(&((s.clamp(-1.0, 1.0) * 32767.0).round() as i16).to_le_bytes());
    }
    v
}

#[cfg(all(test, feature = "pcm-encode"))]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    struct Source {
        bytes: Vec<u8>,
        reads: Arc<Mutex<Vec<(u64, usize)>>>,
    }
    impl ByteSource for Source {
        fn len(&self) -> u64 {
            self.bytes.len() as u64
        }
        fn read_at(&self, offset: u64, buf: &mut [u8]) -> std::io::Result<()> {
            self.reads.lock().unwrap_or_else(std::sync::PoisonError::into_inner).push((offset, buf.len()));
            self.bytes.read_at(offset, buf)
        }
    }
    #[test]
    fn bounded_reads_and_pcm_values() {
        let bytes = write_wav16(&[-1.0, -0.5, 0.0, 0.5, 1.0], 1, 48_000);
        let reads = Arc::new(Mutex::new(Vec::new()));
        let wav = WavRange::open(Source { bytes, reads: reads.clone() }, 64, 384_000).unwrap();
        assert_eq!((wav.frames, wav.channels, wav.rate, wav.bits), (5, 1, 48_000, 16));
        assert!(reads.lock().unwrap().iter().all(|(_, n)| *n <= 40));
        let data = wav.read_frames(1, 3).unwrap();
        assert_eq!(wav.sample(&data, 0, 0), -0.5);
        assert_eq!(wav.sample(&data, 2, 0), 0.5);
        assert!(wav.read_frames(0, 5).is_err());
        assert!(wav.read_frames(3, 1).is_err());
        assert_eq!(reads.lock().unwrap().last(), Some(&(46, 6)));
    }
    #[test]
    fn ixml_fallback_accepts_flat_fields() {
        let base = write_wav16(&[0.0], 1, 48_000);
        let mut bytes = base[..36].to_vec();
        let xml = b"<BWF_TIME_REFERENCE_LOW>5</BWF_TIME_REFERENCE_LOW><BWF_TIME_REFERENCE_HIGH>1</BWF_TIME_REFERENCE_HIGH>";
        bytes.extend_from_slice(b"iXML");
        bytes.extend_from_slice(&(xml.len() as u32).to_le_bytes());
        bytes.extend_from_slice(xml);
        if xml.len() & 1 != 0 {
            bytes.push(0);
        }
        bytes.extend_from_slice(&base[36..]);
        assert_eq!(WavRange::open(bytes.as_slice(), 64, 384_000).unwrap().time_reference, Some((1 << 32) + 5));
    }
}

#[cfg(test)]
mod probe_tests {
    use super::*;
    use std::sync::Mutex;

    /// Records every read, to show the probe stays out of the sample data.
    struct Reads<'a>(&'a [u8], Mutex<Vec<(u64, usize)>>);
    impl ByteSource for Reads<'_> {
        fn len(&self) -> u64 {
            self.0.len() as u64
        }
        fn read_at(&self, offset: u64, buf: &mut [u8]) -> std::io::Result<()> {
            self.1.lock().unwrap_or_else(std::sync::PoisonError::into_inner).push((offset, buf.len()));
            self.0.read_at(offset, buf)
        }
    }

    fn chunk(id: &[u8; 4], body: &[u8]) -> Vec<u8> {
        let mut v = id.to_vec();
        v.extend((body.len() as u32).to_le_bytes());
        v.extend(body);
        if body.len() & 1 == 1 {
            v.push(0);
        }
        v
    }
    fn fmt(tag: u16, channels: u16, bits: u16, extra: &[u8]) -> Vec<u8> {
        let mut f = tag.to_le_bytes().to_vec();
        f.extend(channels.to_le_bytes());
        f.extend(48_000u32.to_le_bytes());
        f.extend((48_000 * u32::from(channels) * u32::from(bits / 8)).to_le_bytes());
        f.extend((channels * bits / 8).to_le_bytes());
        f.extend(bits.to_le_bytes());
        f.extend(extra);
        chunk(b"fmt ", &f)
    }
    /// Extensible tail: cbSize 22, valid bits, channel mask, then the sub-format GUID.
    fn extensible(bits: u16, guid: [u8; 16]) -> Vec<u8> {
        let mut e = 22u16.to_le_bytes().to_vec();
        e.extend(bits.to_le_bytes());
        e.extend(3u32.to_le_bytes());
        e.extend(guid);
        e
    }
    fn riff(chunks: &[Vec<u8>]) -> Vec<u8> {
        let mut v = b"RIFF\0\0\0\0WAVE".to_vec();
        chunks.iter().for_each(|c| v.extend(c));
        v
    }
    /// A `data` chunk header declaring `len` bytes, followed by `present` of them.
    fn data(len: u32, present: usize) -> Vec<u8> {
        let mut v = b"data".to_vec();
        v.extend(len.to_le_bytes());
        v.extend(vec![0x55; present]);
        v
    }

    fn ixml(doc: &str) -> Vec<u8> {
        chunk(b"iXML", doc.as_bytes())
    }
    fn open(chunks: &[Vec<u8>]) -> WavRange<Reads<'static>> {
        let bytes: &'static [u8] = Box::leak(riff(chunks).into_boxed_slice());
        WavRange::open(Reads(bytes, Mutex::default()), 64, 384_000).unwrap()
    }

    /// A recorder may list its tracks in its own order: the name goes with the file channel its
    /// interleave index names, an unnamed or unlisted channel has none, and markup is decoded.
    #[test]
    fn ixml_channel_names_follow_the_interleave_index() {
        let doc = "<?xml version=\"1.0\" encoding=\"UTF-8\"?><BWFXML><TRACK_LIST><TRACK_COUNT>3</TRACK_COUNT>\
            <TRACK><CHANNEL_INDEX>2</CHANNEL_INDEX><INTERLEAVE_INDEX>2</INTERLEAVE_INDEX><NAME>Lav &amp; Ana</NAME></TRACK>\
            <TRACK><CHANNEL_INDEX>1</CHANNEL_INDEX><INTERLEAVE_INDEX>1</INTERLEAVE_INDEX><NAME> Boom </NAME><FUNCTION>MID</FUNCTION></TRACK>\
            <TRACK><CHANNEL_INDEX>4</CHANNEL_INDEX><INTERLEAVE_INDEX>4</INTERLEAVE_INDEX><NAME></NAME></TRACK>\
            </TRACK_LIST></BWFXML>";
        let wav = open(&[fmt(1, 4, 16, &[]), ixml(doc), data(8, 8)]);
        let names: Vec<_> = (0..5).map(|ch| wav.channel_name(ch)).collect();
        assert_eq!(names, [Some("Boom"), Some("Lav & Ana"), None, None, None]);
        assert_eq!(wav.ixml_tracks[1].function, "MID");
        assert_eq!(wav.channel_name(usize::MAX), None, "a channel past the file's has no name");
        // A mono file names only its one channel, whatever the list holds beyond it.
        let mono = open(&[fmt(1, 1, 16, &[]), ixml(doc), data(2, 2)]);
        assert_eq!((mono.channel_name(0), mono.channel_name(1)), (Some("Boom"), None));
    }

    /// Without interleave indices the list goes by position. A document the reader won't parse (a
    /// doctype, another root) names nothing, and an index that is not a plain number is dropped.
    #[test]
    fn ixml_track_lists_without_indices_or_well_formed_markup() {
        let positional = "<BWFXML><TRACK_LIST><TRACK><NAME>A</NAME></TRACK><TRACK><NAME>B</NAME></TRACK></TRACK_LIST></BWFXML>";
        let wav = open(&[fmt(1, 2, 16, &[]), ixml(positional), data(4, 4)]);
        assert_eq!((wav.channel_name(0), wav.channel_name(1)), (Some("A"), Some("B")));
        let doctype = "<!DOCTYPE BWFXML [<!ENTITY x \"Boom\">]><BWFXML><TRACK_LIST><TRACK><NAME>&x;</NAME></TRACK></TRACK_LIST></BWFXML>";
        let other = "<OTHER><TRACK_LIST><TRACK><NAME>Boom</NAME></TRACK></TRACK_LIST></OTHER>";
        for doc in [doctype, other] {
            assert!(open(&[fmt(1, 1, 16, &[]), ixml(doc), data(2, 2)]).ixml_tracks.is_empty(), "{doc}");
        }
        let signed = "<BWFXML><TRACK_LIST><TRACK><INTERLEAVE_INDEX>+1</INTERLEAVE_INDEX><NAME>Boom</NAME></TRACK></TRACK_LIST></BWFXML>";
        let wav = open(&[fmt(1, 1, 16, &[]), ixml(signed), data(2, 2)]);
        assert_eq!(wav.ixml_tracks[0].interleave_index, None);
        assert_eq!(wav.channel_name(0), Some("Boom"), "with no usable index, by position");
        let nested = "<BWFXML><TRACK_LIST><TRACK><INTERLEAVE_INDEX>1<X/>2</INTERLEAVE_INDEX><NAME>Boom</NAME></TRACK></TRACK_LIST></BWFXML>";
        assert_eq!(open(&[fmt(1, 1, 16, &[]), ixml(nested), data(2, 2)]).ixml_tracks[0].interleave_index, None, "an index with markup in it");
        // A document longer than the reader reads names nothing, though its first MiB is a whole list.
        let long = format!("{positional}{}", " ".repeat(IXML_MAX as usize));
        assert!(open(&[fmt(1, 2, 16, &[]), ixml(&long), data(4, 4)]).ixml_tracks.is_empty());
        // Zero padding, or one name in an 8-bit encoding, keeps the other names.
        let two = "<BWFXML><TRACK_LIST><TRACK><NAME>Boom</NAME></TRACK><TRACK><NAME>Lav</NAME></TRACK></TRACK_LIST></BWFXML>";
        for pad in [1, 7] {
            let padded = [two.as_bytes(), &vec![0; pad]].concat();
            let wav = open(&[fmt(1, 2, 16, &[]), chunk(b"iXML", &padded), data(4, 4)]);
            assert_eq!((wav.channel_name(0), wav.channel_name(1)), (Some("Boom"), Some("Lav")), "{pad} zero bytes");
        }
        // "Lavé" with the é as one Latin-1 byte
        let latin1: Vec<u8> = two.replace("Lav", "Lav\u{1}").bytes().map(|b| if b == 1 { 0xE9 } else { b }).collect();
        let wav = open(&[fmt(1, 2, 16, &[]), chunk(b"iXML", &latin1), data(4, 4)]);
        assert_eq!(wav.channel_name(0), Some("Boom"), "a stray byte in one name costs only that name's letter");
        // UTF-16 with a byte-order mark, padded with zero bytes
        let utf16: Vec<u8> = [0xFF, 0xFE].into_iter().chain(two.encode_utf16().flat_map(u16::to_le_bytes)).chain([0, 0]).collect();
        let wav = open(&[fmt(1, 2, 16, &[]), chunk(b"iXML", &utf16), data(4, 4)]);
        assert_eq!((wav.channel_name(0), wav.channel_name(1)), (Some("Boom"), Some("Lav")), "padded UTF-16");
        // The first iXML chunk names the tracks; a broken second one changes nothing.
        let wav = open(&[fmt(1, 2, 16, &[]), ixml(two), ixml("<BWFXML><TRACK_LIST>"), data(4, 4)]);
        assert_eq!(wav.channel_name(0), Some("Boom"));
    }

    // Ported from SoundCraft's `wav_info` test, plus the data placement it did not report.
    #[test]
    fn headers_are_read_without_sample_data() {
        let bytes = riff(&[chunk(b"JUNK", &[0; 3]), fmt(1, 2, 24, &[]), data(6 * 1000, 600)]);
        let src = Reads(&bytes, Mutex::default());
        let h = probe_header(&src).unwrap();
        assert_eq!((h.channels, h.rate, h.bits, h.frames()), (2, 48_000, 24, Some(1000)));
        assert!(h.integer_pcm);
        assert_eq!(h.data_offset, (bytes.len() - 600) as u64);
        let reads = src.1.lock().unwrap();
        assert!(reads.iter().all(|&(off, n)| off + n as u64 <= h.data_offset), "{reads:?}");
        assert!(probe_header(b"RIFX\0\0\0\0WAVE".as_slice()).is_err());
    }

    #[test]
    fn float_is_reported_and_integer_is_eligible() {
        let float = probe_header(riff(&[fmt(3, 1, 32, &[]), data(400, 0)]).as_slice()).unwrap();
        let int = probe_header(riff(&[fmt(1, 1, 32, &[]), data(400, 0)]).as_slice()).unwrap();
        assert!(!float.integer_pcm && int.integer_pcm);
        assert_eq!(float.frames(), int.frames());
    }

    #[test]
    fn extensible_needs_the_whole_pcm_guid() {
        let probe = |guid: [u8; 16]| probe_header(riff(&[fmt(0xFFFE, 2, 16, &extensible(16, guid)), data(4, 4)]).as_slice()).unwrap();
        assert!(probe(SUBTYPE_PCM).integer_pcm);
        let mut float = SUBTYPE_PCM;
        float[0] = 3;
        assert!(!probe(float).integer_pcm);
        // the first two bytes still say PCM; a damaged tail of the GUID is not PCM
        let mut tail = SUBTYPE_PCM;
        tail[15] ^= 1;
        let damaged = probe(tail);
        assert!(!damaged.integer_pcm);
        assert_eq!(damaged.sub_format, Some(tail));
        // an extensible chunk too short to hold the GUID is not PCM either
        let short = probe_header(riff(&[fmt(0xFFFE, 2, 16, &[0, 0]), data(4, 4)]).as_slice()).unwrap();
        assert!(!short.integer_pcm && short.sub_format.is_none());
    }

    #[test]
    fn odd_chunks_are_padded() {
        let padded = riff(&[chunk(b"LIST", &[7; 5]), fmt(1, 1, 16, &[]), data(2, 2)]);
        assert_eq!(probe_header(padded.as_slice()).unwrap().channels, 1);
        // the same file without the pad byte misaligns every later chunk header
        let pad = 12 + 8 + 5;
        assert_eq!(padded[pad], 0);
        let unpadded = [&padded[..pad], &padded[pad + 1..]].concat();
        assert!(probe_header(unpadded.as_slice()).is_err());
    }

    #[test]
    fn truncated_headers_are_errors() {
        let bytes = riff(&[chunk(b"JUNK", &[0; 3]), fmt(0xFFFE, 2, 24, &extensible(24, SUBTYPE_PCM)), data(600, 0)]);
        assert!(probe_header(bytes.as_slice()).is_ok());
        for n in 0..bytes.len() {
            assert!(probe_header(&bytes[..n]).is_err(), "prefix of {n} bytes");
        }
        let fmt_body = 12 + 12 + 8;
        let cut = probe_header(&bytes[..fmt_body + 10]);
        assert!(matches!(&cut, Err(AudioError::Malformed(m)) if m.contains("truncated")), "{cut:?}");
        let short = riff(&[chunk(b"fmt ", &[1, 0, 1, 0, 0x80, 0xbb, 0, 0, 0, 0, 0, 0, 0, 0]), data(2, 2)]);
        assert!(matches!(probe_header(short.as_slice()), Err(AudioError::Malformed(m)) if m.contains("truncated")));
    }

    #[test]
    fn truncated_data_is_reported_not_refused() {
        let h = probe_header(riff(&[fmt(1, 2, 16, &[]), data(4000, 40)]).as_slice()).unwrap();
        assert!(h.data_in_file < h.data_len);
        assert_eq!(h.frames(), Some(1000));
    }

    #[test]
    fn oversized_fmt_reads_stay_bounded() {
        // a fmt chunk claiming far more than the file holds is a truncation error, not an allocation
        let mut huge = riff(&[fmt(1, 1, 16, &[]), data(2, 2)]);
        huge[16..20].copy_from_slice(&u32::MAX.to_le_bytes());
        let src = Reads(&huge, Mutex::default());
        assert!(matches!(probe_header(&src), Err(AudioError::Malformed(m)) if m.contains("truncated")));
        // a long fmt chunk that is present is read only as far as the extensible layout
        let long = riff(&[fmt(0xFFFE, 1, 16, &[extensible(16, SUBTYPE_PCM), vec![9; 200]].concat()), data(2, 2)]);
        let src = Reads(&long, Mutex::default());
        assert!(probe_header(&src).unwrap().integer_pcm);
        assert!(src.1.lock().unwrap().iter().all(|&(_, n)| n as u64 <= FMT_READ));
    }

    #[test]
    fn data_past_the_chunk_limit_is_not_found() {
        let file = |junk: usize| {
            let mut c = vec![fmt(1, 1, 16, &[])];
            c.extend(std::iter::repeat_n(chunk(b"JUNK", &[]), junk));
            c.push(data(2, 2));
            riff(&c)
        };
        // fmt, the junk, then data: data as the last chunk allowed is found, one later is not
        assert!(probe_header(file(MAX_HEADER_CHUNKS - 2).as_slice()).is_ok());
        let far = probe_header(file(MAX_HEADER_CHUNKS - 1).as_slice());
        assert!(matches!(&far, Err(AudioError::Malformed(m)) if m.contains("not found")), "{far:?}");
    }

    #[test]
    fn compressed_formats_have_no_frame_count() {
        // IMA ADPCM, mono, 4 bits: one 256-byte block holds 505 frames, which no PCM formula gives
        let adpcm = probe_header(riff(&[fmt(0x11, 1, 4, &[2, 0, 0xf9, 1]), data(256, 256)]).as_slice()).unwrap();
        assert!(!adpcm.integer_pcm && !adpcm.uncompressed());
        assert_eq!(adpcm.frames(), None);
        // float, plain or extensible, keeps its frame count
        let float = probe_header(riff(&[fmt(0xFFFE, 2, 32, &extensible(32, SUBTYPE_IEEE_FLOAT)), data(80, 80)]).as_slice()).unwrap();
        assert!(!float.integer_pcm && float.frames().is_some_and(|f| f > 0));
    }

    #[test]
    fn compressed_formats_may_declare_zero_bits() {
        // MPEG-1 Layer III, stereo: no fixed sample width, so wBitsPerSample is zero
        let bytes = riff(&[fmt(0x55, 2, 0, &[[12, 0].as_slice(), &[0; 12]].concat()), data(418, 418)]);
        let src = Reads(&bytes, Mutex::default());
        let mp3 = probe_header(&src).unwrap();
        assert_eq!((mp3.format_tag, mp3.channels, mp3.bits), (0x55, 2, 0), "the format is reported as written");
        assert!(!mp3.uncompressed() && !mp3.integer_pcm);
        assert_eq!(mp3.frames(), None);
        let reads = src.1.lock().unwrap();
        assert!(reads.iter().all(|&(off, n)| off + n as u64 <= mp3.data_offset), "{reads:?}");
        assert!(matches!(probe_header_with(bytes.as_slice(), ProbeOptions::integer_pcm_only()), Err(AudioError::Unsupported(_))));
        // uncompressed formats still need a sample size: PCM, float, and their extensible forms
        for zero in [
            fmt(1, 1, 0, &[]),
            fmt(3, 1, 0, &[]),
            fmt(0xFFFE, 1, 0, &extensible(0, SUBTYPE_PCM)),
            fmt(0xFFFE, 1, 0, &extensible(0, SUBTYPE_IEEE_FLOAT)),
        ] {
            assert!(matches!(probe_header(riff(&[zero, data(2, 2)]).as_slice()), Err(AudioError::Malformed(_))));
        }
    }

    #[test]
    fn integer_pcm_only_refuses_at_fmt() {
        let mut c = vec![fmt(3, 1, 32, &[])];
        c.extend(std::iter::repeat_n(chunk(b"JUNK", &[]), 1000));
        c.push(data(4, 4));
        let bytes = riff(&c);
        let src = Reads(&bytes, Mutex::default());
        assert!(matches!(probe_header_with(&src, ProbeOptions::integer_pcm_only()), Err(AudioError::Unsupported(_))));
        let early = src.1.lock().unwrap().len();
        // without the option the same file is walked to its data and reported as float
        let src = Reads(&bytes, Mutex::default());
        assert!(!probe_header(&src).unwrap().integer_pcm);
        assert!(early * 10 < src.1.lock().unwrap().len());
        // integer PCM passes the option untouched
        let pcm = riff(&[fmt(1, 1, 16, &[]), data(2, 2)]);
        assert_eq!(probe_header_with(pcm.as_slice(), ProbeOptions::integer_pcm_only()).unwrap(), probe_header(pcm.as_slice()).unwrap());
    }

    #[test]
    fn a_later_fmt_does_not_clear_an_earlier_refusal() {
        let mixed = probe_header(riff(&[fmt(3, 1, 32, &[]), fmt(1, 1, 16, &[]), data(2, 2)]).as_slice()).unwrap();
        assert_eq!(mixed.bits, 16);
        assert!(!mixed.integer_pcm);
    }

    #[test]
    fn frames_come_from_the_last_fmt() {
        // Float, then 16-bit PCM: the refusal sticks, but the frame size is the PCM one.
        let float_then_pcm = probe_header(riff(&[fmt(3, 1, 32, &[]), fmt(1, 1, 16, &[]), data(8, 8)]).as_slice()).unwrap();
        assert!(!float_then_pcm.integer_pcm);
        assert_eq!(float_then_pcm.frames(), Some(4));
        // PCM, then ADPCM: the last format is compressed, so there is no frame count.
        let pcm_then_adpcm = probe_header(riff(&[fmt(1, 1, 16, &[]), fmt(0x11, 1, 4, &[]), data(8, 8)]).as_slice()).unwrap();
        assert!(!pcm_then_adpcm.uncompressed() && pcm_then_adpcm.frames().is_none());
    }

    #[test]
    fn data_needs_a_usable_fmt_first() {
        assert!(probe_header(riff(&[data(2, 2), fmt(1, 1, 16, &[])]).as_slice()).is_err());
        assert!(probe_header(riff(&[fmt(1, 0, 16, &[]), data(2, 2)]).as_slice()).is_err());
        assert!(probe_header(riff(&[fmt(1, 1, 16, &[])]).as_slice()).is_err());
    }
}
