//! Clean-room MPEG-2 Systems demuxer (ITU-T H.222.0 | ISO/IEC 13818-1).
//!
//! - **Transport Stream**: 188-byte packets, 192-byte BDAV / AVCHD packets (`.m2ts`, `.mts`:
//!   a 4-byte arrival timestamp before each packet) and 204-byte packets (Reed-Solomon parity).
//!   PAT / PMT (sections reassembled across packets, CRC checked), PES reassembly, PCR, PTS/DTS
//!   (33-bit wrap-around unwrapped), discontinuity indicators.
//! - **Program Stream** (`.mpg`, `.vob`, `.mod`, `.tod`): MPEG-2 and ISO/IEC 11172-1 (MPEG-1)
//!   packs, system headers, program stream maps, DVD private stream 1 sub-streams (AC-3, DTS,
//!   LPCM).
//! - **Elementary streams** are split into access units on open — coded frames for MPEG-1/2
//!   video (picture start codes, field pairs), H.264 and HEVC (access unit delimiters / first
//!   slice of a picture), audio frames for MPEG audio, ADTS / LATM AAC, AC-3 and E-AC-3, Opus
//!   access units (by their control headers), PES packets for LPCM, AV1 and MPEG-4 Part 2 video.
//!   Each unit has its PTS/DTS (a PES timestamp belongs to the first access unit that starts in
//!   the packet), random-access flag and, for MPEG video, picture type, temporal reference and field
//!   structure. That index is the seeking table.
//! - Units are read back on demand by re-reading the file from the unit's first packet, so the
//!   index costs a few dozen bytes per access unit.
//! - [`mux`] writes one program as a transport stream to any `io::Write`, frame by frame.
//! - An app can keep indexes between runs: [`open`] takes a file's index from the [`IndexStore`]
//!   registered with [`set_index_store`] when the store has it, and saves it there after a scan
//!   (for a source with a [`ByteSource::content_version`], such as a `FileReader`).
//!
//! The module does no decoding. No dependencies beyond `std`, no `unsafe`, builds for
//! `wasm32-unknown-unknown`.
//!
//! From FilmCraft's `filmcraft-mpegts` (storytold/filmcraft@4bec22b). Public items keep their names.
//! `ByteSource` is the crate's one source trait.

#![warn(missing_docs)]

mod es;
pub use es::{FrameInfo, frame_bytes, frame_info, sei_has_recovery_point};
mod index_store;
pub use index_store::{IndexStore, set_index_store};
pub mod mux;
mod pes;
mod ps;
mod ts;

use std::fmt;
use std::io;

pub use crate::source::{ByteSource, ReadSeekSource};

/// Errors from reading a transport or program stream.
#[non_exhaustive]
#[derive(Debug)]
pub enum Error {
    /// Neither a transport stream nor a program stream.
    NotMpeg,
    /// Reading the source failed.
    Io(io::Error),
    /// Structurally invalid data.
    Invalid(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::NotMpeg => write!(f, "not an MPEG transport or program stream"),
            Error::Io(e) => write!(f, "I/O: {e}"),
            Error::Invalid(s) => write!(f, "invalid stream: {s}"),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Error::Io(e) => Some(e),
            _ => None,
        }
    }
}

impl From<io::Error> for Error {
    fn from(e: io::Error) -> Self {
        Error::Io(e)
    }
}

/// Result alias for this module.
pub type Result<T> = std::result::Result<T, Error>;

/// Read as much as is available at `offset` (up to `buf.len()`); returns the count.
pub(crate) fn read_some<S: ByteSource + ?Sized>(src: &S, offset: u64, buf: &mut [u8]) -> io::Result<usize> {
    let len = src.len();
    if offset >= len {
        return Ok(0);
    }
    let n = ((len - offset) as usize).min(buf.len());
    src.read_at(offset, &mut buf[..n])?;
    Ok(n)
}

/// The container layout.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    /// Transport stream with `packet_size`-byte packets whose 0x47 sync byte is at `sync_offset`
    /// (4 for 192-byte BDAV packets).
    Ts {
        /// 188, 192 or 204.
        packet_size: usize,
        /// Offset of the sync byte in a packet.
        sync_offset: usize,
    },
    /// Program stream (`mpeg1`: ISO/IEC 11172-1 packs).
    Ps {
        /// ISO/IEC 11172-1 packs.
        mpeg1: bool,
    },
}

impl Format {
    /// A display name: `"MPEG-2 TS"`, `"MPEG-2 PS"`…
    pub fn name(&self) -> &'static str {
        match self {
            Format::Ts { packet_size: 192, .. } => "MPEG-2 TS (BDAV/AVCHD)",
            Format::Ts { .. } => "MPEG-2 TS",
            Format::Ps { mpeg1: true } => "MPEG-1 System",
            Format::Ps { mpeg1: false } => "MPEG-2 PS",
        }
    }
}

/// Recognise a transport stream (five consecutive sync bytes at one of the packet sizes, within
/// the first packets) or a program stream (a pack header).
pub fn sniff(head: &[u8]) -> Option<Format> {
    for (size, off) in [(188usize, 0usize), (192, 4), (204, 0)] {
        for start in 0..size.min(head.len()) {
            let ok = (0..5).all(|k| head.get(start + off + k * size) == Some(&0x47));
            if ok {
                return Some(Format::Ts { packet_size: size, sync_offset: off });
            }
        }
    }
    // a pack header, possibly after a few zero bytes
    let z = head.iter().take(64).take_while(|&&b| b == 0).count();
    let p = z.saturating_sub(2);
    if head.len() >= p + 5 && head[p..p + 4] == [0, 0, 1, 0xBA] {
        return Some(Format::Ps { mpeg1: head[p + 4] >> 6 != 1 });
    }
    None
}

/// What kind of media a stream carries.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Pictures.
    Video,
    /// Sound.
    Audio,
    /// Subtitles (PGS, DVB, teletext).
    Subtitle,
    /// Anything else.
    Other,
}

/// What an elementary stream carries.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Codec {
    /// MPEG-1 video (ISO/IEC 11172-2).
    Mpeg1Video,
    /// MPEG-2 video (H.262).
    Mpeg2Video,
    /// H.264 / AVC, Annex B.
    H264,
    /// H.265 / HEVC, Annex B.
    Hevc,
    /// MPEG-4 Part 2 visual (ISO/IEC 14496-2), stream type 0x10.
    Mpeg4Part2,
    /// AV1 (stream type 0x06 with the registration descriptor "AV01"). [`File::read_unit`]
    /// returns each access unit in the low overhead bitstream format, without start codes,
    /// emulation prevention bytes or temporal delimiters; the AV1 video descriptor is in
    /// [`Stream::av1c`].
    Av1,
    /// MPEG-1/2 audio (layers I-III; the layer is in each frame header).
    MpegAudio,
    /// AAC in ADTS frames.
    AacAdts,
    /// AAC in LATM/LOAS frames.
    AacLatm,
    /// AC-3.
    Ac3,
    /// E-AC-3.
    Eac3,
    /// DTS.
    Dts,
    /// Opus (stream type 0x06 with the registration descriptor "Opus"). Each unit is one Opus
    /// access unit without its control header; the channel configuration and the trims are in
    /// [`Stream::opus`].
    Opus,
    /// Dolby TrueHD.
    TrueHd,
    /// Blu-ray / AVCHD LPCM (a 4-byte header per PES packet, big-endian samples).
    LpcmBluray,
    /// DVD LPCM (program stream private stream 1; format in [`Stream::lpcm`]).
    LpcmDvd,
    /// Subtitles; the text names the format.
    Subtitle(&'static str),
    /// Anything else: the stream type.
    Unknown(u8),
}

impl Codec {
    /// A display name: `"H.264"`, `"AAC (ADTS)"`, `"stream type 0x42"`.
    pub fn name(&self) -> String {
        match self {
            Codec::Mpeg1Video => "MPEG-1 Video".into(),
            Codec::Mpeg2Video => "MPEG-2 Video".into(),
            Codec::H264 => "H.264".into(),
            Codec::Hevc => "HEVC".into(),
            Codec::Mpeg4Part2 => "MPEG-4 Part 2".into(),
            Codec::Av1 => "AV1".into(),
            Codec::MpegAudio => "MPEG Audio".into(),
            Codec::AacAdts => "AAC (ADTS)".into(),
            Codec::AacLatm => "AAC (LATM)".into(),
            Codec::Ac3 => "AC-3".into(),
            Codec::Eac3 => "E-AC-3".into(),
            Codec::Dts => "DTS".into(),
            Codec::Opus => "Opus".into(),
            Codec::TrueHd => "Dolby TrueHD".into(),
            Codec::LpcmBluray => "LPCM (Blu-ray)".into(),
            Codec::LpcmDvd => "LPCM (DVD)".into(),
            Codec::Subtitle(s) => (*s).into(),
            Codec::Unknown(t) => format!("stream type 0x{t:02x}"),
        }
    }
    /// The crate-wide identifier. MPEG-1 video reports [`CodecId::Mpeg2Video`] (an MPEG-2
    /// decoder decodes it), MPEG audio reports [`CodecId::Mp2`] whatever its layer (the layer is
    /// in each frame header: [`frame_info`]'s `variant`), and DTS, TrueHD and subtitles have no
    /// identifier.
    ///
    /// [`CodecId::Mpeg2Video`]: crate::CodecId::Mpeg2Video
    /// [`CodecId::Mp2`]: crate::CodecId::Mp2
    pub fn codec_id(&self) -> crate::CodecId {
        use crate::CodecId as Id;
        match self {
            Codec::Mpeg1Video | Codec::Mpeg2Video => Id::Mpeg2Video,
            Codec::H264 => Id::H264,
            Codec::Hevc => Id::Hevc,
            Codec::Mpeg4Part2 => Id::Mpeg4Video,
            Codec::Av1 => Id::Av1,
            Codec::MpegAudio => Id::Mp2,
            Codec::AacAdts | Codec::AacLatm => Id::Aac,
            Codec::Ac3 => Id::Ac3,
            Codec::Eac3 => Id::Eac3,
            Codec::Opus => Id::Opus,
            Codec::LpcmBluray | Codec::LpcmDvd => Id::Pcm,
            Codec::Dts | Codec::TrueHd | Codec::Subtitle(_) | Codec::Unknown(_) => Id::Unknown,
        }
    }

    /// The kind of media.
    pub fn kind(&self) -> Kind {
        match self {
            Codec::Mpeg1Video | Codec::Mpeg2Video | Codec::H264 | Codec::Hevc | Codec::Mpeg4Part2 | Codec::Av1 => Kind::Video,
            Codec::MpegAudio
            | Codec::AacAdts
            | Codec::AacLatm
            | Codec::Ac3
            | Codec::Eac3
            | Codec::Dts
            | Codec::Opus
            | Codec::TrueHd
            | Codec::LpcmBluray
            | Codec::LpcmDvd => Kind::Audio,
            Codec::Subtitle(_) => Kind::Subtitle,
            Codec::Unknown(_) => Kind::Other,
        }
    }
}

/// MPEG-1/2 video picture properties of an access unit (its first picture).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PictureInfo {
    /// 1 I, 2 P, 3 B, 4 D.
    pub coding_type: u8,
    /// `temporal_reference`: display order within the GOP.
    pub temporal_reference: u16,
    /// 1 top field, 2 bottom field, 3 frame (two field pictures form one unit).
    pub structure: u8,
    /// `top_field_first` of the picture coding extension.
    pub top_field_first: bool,
    /// `repeat_first_field` (pulldown).
    pub repeat_first_field: bool,
    /// `progressive_frame`.
    pub progressive_frame: bool,
    /// A sequence header precedes the picture in this unit.
    pub sequence_header: bool,
    /// A GOP header precedes the picture (and its flags).
    pub gop: bool,
    /// `closed_gop` of that GOP header.
    pub closed_gop: bool,
    /// `broken_link` of that GOP header.
    pub broken_link: bool,
}

/// One access unit (a coded frame, an audio frame, or an LPCM PES packet).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Unit {
    /// Presentation / decoding time stamps, 90 kHz, 33-bit wrap-around unwrapped.
    pub pts: Option<i64>,
    /// See `pts`.
    pub dts: Option<i64>,
    /// Decoding can start here (I / IDR / IRAP pictures, MPEG-4 Part 2 I-VOPs, AV1 units whose
    /// packet sets the random access indicator; every audio frame).
    pub key: bool,
    /// No other unit depends on it (B pictures of MPEG-1/2 video, MPEG-4 Part 2 B-VOPs,
    /// non-reference H.264/HEVC).
    pub disposable: bool,
    /// Bytes of elementary stream (for AV1, with its start codes and emulation prevention
    /// bytes).
    pub size: u32,
    /// TS: byte offset of the packet holding the first byte; PS: byte offset of its PES packet.
    pub(crate) pos: u64,
    /// Offset of the first byte within that packet's elementary-stream payload.
    pub(crate) offset: u32,
    /// MPEG-1/2 video: the picture's properties.
    pub picture: Option<PictureInfo>,
}

/// DVD LPCM format (from the private stream 1 header).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LpcmFormat {
    /// Samples per second.
    pub sample_rate: u32,
    /// Channel count.
    pub channels: u32,
    /// Bits per sample (16, 20 or 24).
    pub bits: u32,
}

/// An Opus stream's channel configuration (the Opus audio descriptor of the Opus transport
/// draft, with the fixed configurations of its table 4-3 written out) and its trims.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpusConfig {
    /// Output channels.
    pub channels: u8,
    /// Channel mapping family (RFC 7845 §5.1.1): 0, 1 or 255.
    pub family: u8,
    /// Opus streams in each access unit.
    pub streams: u8,
    /// Streams that decode to two channels.
    pub coupled: u8,
    /// For each output channel, the coded channel it is taken from, or 255 for silence.
    pub mapping: Vec<u8>,
    /// The units whose control header carries a start or end trim, in unit order.
    pub trims: Vec<OpusTrim>,
}

/// Samples at 48 kHz that a unit's control header says to discard.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct OpusTrim {
    /// Index of the unit in [`Stream::units`].
    pub unit: usize,
    /// Samples to discard from the start of the unit.
    pub start: u16,
    /// Samples to discard from the end of the unit.
    pub end: u16,
}

impl OpusConfig {
    /// The `OpusHead` identification header (RFC 7845 §5.1) for this configuration. Its pre-skip
    /// is the sum of the start trims of the units that open the stream (units 0, 1, 2 and so on,
    /// as long as each one has a start trim), at most 65 535; a start trim later in the stream,
    /// after a discontinuity, stays in [`OpusConfig::trims`] only. Its input sample rate is 48 kHz
    /// and its output gain 0.
    pub fn opus_head(&self) -> Vec<u8> {
        let pre_skip =
            self.trims.iter().enumerate().take_while(|&(k, t)| t.unit == k && t.start > 0).fold(0u16, |a, (_, t)| a.saturating_add(t.start));
        let mut v = b"OpusHead".to_vec();
        v.push(1);
        v.push(self.channels);
        v.extend_from_slice(&pre_skip.to_le_bytes());
        v.extend_from_slice(&48_000u32.to_le_bytes());
        v.extend_from_slice(&0i16.to_le_bytes());
        v.push(self.family);
        if self.family != 0 {
            v.extend_from_slice(&[self.streams, self.coupled]);
            v.extend_from_slice(&self.mapping);
        }
        v
    }
}

/// Where a stream's PES packets come from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StreamId {
    /// Transport stream PID.
    Pid(u16),
    /// Program stream stream_id, and the private stream 1 sub-stream id.
    Ps {
        /// PES stream_id.
        stream_id: u8,
        /// Private stream 1 sub-stream id.
        sub_id: Option<u8>,
    },
}

/// One elementary stream and its access-unit table.
#[derive(Clone, Debug)]
pub struct Stream {
    /// Where its PES packets come from.
    pub id: StreamId,
    /// PMT stream_type (TS), or the equivalent for program streams.
    pub stream_type: u8,
    /// What it carries.
    pub codec: Codec,
    /// ISO 639 language code from the PMT.
    pub language: Option<String>,
    /// The access units, in stream order.
    pub units: Vec<Unit>,
    /// DVD LPCM: the sample format.
    pub lpcm: Option<LpcmFormat>,
    /// Opus: the channel configuration from the PMT's Opus audio descriptor, and the trims of the
    /// units' control headers. `None` when the descriptor is missing or not valid.
    pub opus: Option<OpusConfig>,
    /// AV1: the first four bytes of an ISOBMFF `av1C` record, from the PMT's AV1 video
    /// descriptor (marker and version, profile and level, tier and color format, initial
    /// presentation delay). `None` without a valid descriptor.
    pub av1c: Option<[u8; 4]>,
    /// PES packets seen.
    pub pes_packets: u64,
    /// Bytes of payload ignored because the stream could not be split (e.g. before the first
    /// frame header).
    pub skipped_bytes: u64,
}

impl Stream {
    /// The kind of media.
    pub fn kind(&self) -> Kind {
        self.codec.kind()
    }
    /// What a decoder needs for this stream, in the container-neutral form the codec crates take:
    /// the codec ([`Codec::codec_id`]) and, for DVD LPCM, the sample format (big-endian). Opus
    /// gets its `OpusHead` header ([`OpusConfig::opus_head`]), 48 kHz and its channel count, and
    /// AV1 the four bytes of [`Stream::av1c`]. The other streams carry their configuration in
    /// band, so `extradata` is empty: H.264 and HEVC are Annex B with their parameter sets,
    /// MPEG-4 Part 2 has its configuration headers before its keyframes, AAC is ADTS or LATM
    /// frames, and a Blu-ray LPCM packet starts with its own 4-byte format header.
    pub fn codec_params(&self) -> crate::CodecParams {
        let mut p = crate::CodecParams::new(self.codec.codec_id());
        if let Some(f) = self.lpcm {
            let n = |v: u32| u16::try_from(v).unwrap_or(0);
            p = p.with_sample_rate(f.sample_rate).with_channels(n(f.channels)).with_pcm(crate::PcmFormat::int(n(f.bits), true, true));
        }
        if let (Codec::Opus, Some(o)) = (&self.codec, &self.opus) {
            p = p.with_sample_rate(48_000).with_channels(u16::from(o.channels)).with_extradata(o.opus_head());
        }
        if let (Codec::Av1, Some(c)) = (&self.codec, self.av1c) {
            p = p.with_extradata(c.to_vec());
        }
        p
    }
    /// First and last presentation timestamps (90 kHz) of the stream's units.
    pub fn pts_range(&self) -> Option<(i64, i64)> {
        let mut it = self.units.iter().filter_map(|u| u.pts);
        let first = it.next()?;
        Some(it.fold((first, first), |(a, b), p| (a.min(p), b.max(p))))
    }
}

/// A demuxed file: its streams with their access-unit tables.
#[derive(Clone, Debug)]
pub struct File {
    /// The container layout.
    pub format: Format,
    /// The elementary streams (TS: in PMT order).
    pub streams: Vec<Stream>,
    /// Program number of the program the streams belong to (TS).
    pub program: Option<u16>,
    /// Smallest and largest PCR (27 MHz, unwrapped) or SCR. For a transport stream this is the
    /// clock of the PMT's PCR_PID; without a PMT, of the first PID seen carrying a PCR. `None` if
    /// that PID never carries one.
    pub pcr_range: Option<(i64, i64)>,
    /// Problems found while scanning (lost sync, CRC errors, continuity errors…).
    pub warnings: Vec<String>,
}

/// Largest unit `read_unit` returns. The biggest real units are intra pictures (a few MB at
/// 4K/8K broadcast rates); a stream without PES timestamps can make one unit of a whole PID.
pub const MAX_UNIT_BYTES: u32 = 128 << 20;

/// Bytes reserved up front by `read_unit`; the buffer grows beyond this only as data is read.
const UNIT_PREALLOC: usize = 1 << 20;

impl File {
    /// The first stream of `kind` whose codec satisfies `f`.
    pub fn find(&self, kind: Kind, f: impl Fn(&Codec) -> bool) -> Option<usize> {
        self.streams.iter().position(|s| s.kind() == kind && !s.units.is_empty() && f(&s.codec))
    }

    /// Read access unit `i` of stream `s`. An AV1 unit comes back in the low overhead bitstream
    /// format ([`Codec::Av1`]), so it can be shorter than [`Unit::size`].
    pub fn read_unit<S: ByteSource + ?Sized>(&self, src: &S, s: usize, i: usize) -> Result<Vec<u8>> {
        let st = self.streams.get(s).ok_or_else(|| Error::Invalid("no such stream".into()))?;
        let u = st.units.get(i).ok_or_else(|| Error::Invalid("no such unit".into()))?;
        if u.size > MAX_UNIT_BYTES {
            return Err(Error::Invalid(format!("unit {i} is {} bytes (limit {MAX_UNIT_BYTES})", u.size)));
        }
        // grow as bytes arrive: a damaged table must not reserve more than the file can supply
        let mut out = Vec::with_capacity((u.size as usize).min(UNIT_PREALLOC));
        match self.format {
            Format::Ts { packet_size, sync_offset } => ts::read(src, packet_size, sync_offset, st, u, &mut out)?,
            Format::Ps { .. } => ps::read(src, st, u, &mut out)?,
        }
        if out.len() < u.size as usize {
            return Err(Error::Invalid(format!("unit {i} truncated ({} of {} bytes)", out.len(), u.size)));
        }
        if st.codec == Codec::Av1 {
            es::av1_obus(&mut out);
        }
        Ok(out)
    }
}

/// Scan a transport or program stream and index its access units.
///
/// The index is taken from the [`IndexStore`] registered with [`set_index_store`] when the store
/// holds this file's, and saved there after a scan. A file whose [`ByteSource::content_version`]
/// is another one once its index is loaded is scanned, and one whose version is another one after
/// the scan is not saved. A write that leaves the version as it was, or brings it back by then (on
/// Windows, one that sets the modification time back), is not seen. Only a source with a content
/// version (a file on disk read through a `FileReader`, on Unix also a `std::fs::File`) uses the
/// store; see the store for how a file is known and its saved index checked.
pub fn open<S: ByteSource + ?Sized>(src: &S) -> Result<File> {
    let Some(store) = index_store::index_store() else { return scan(src, read_head(src)?.1) };
    let mut known = Known::read(src)?;
    let saved = known.key.as_deref().and_then(|key| store.load(key)).and_then(|bytes| index_store::decode(&bytes, known.len));
    // An index that does not fit the file: scanned as if there were none, and saved again.
    let saved = saved.filter(|file| index_store::fits(file, known.format, src));
    // Written since the key was made: the saved index may not be the one of the bytes the file
    // holds now, nor the format its own. The scan's is then kept under a key of the file as it is
    // now. A file written while that is read is read again, a few times at most.
    let mut rereads = 0;
    while rereads < MAX_REREADS && src.content_version() != known.version {
        known = Known::read(src)?;
        rereads += 1;
    }
    if rereads == 0
        && let Some(file) = saved
    {
        return Ok(file);
    }
    let file = scan(src, known.format)?;
    // A file whose content version is another one after the scan (written meanwhile) is not saved:
    // its index may not be the one of the bytes the key was made from. A version that changed and is
    // back by now is not seen here.
    if let Some(key) = known.key.as_deref()
        && src.content_version() == known.version
        && let Some(bytes) = index_store::encode(&file, known.len)
    {
        store.save(key, &bytes);
    }
    Ok(file)
}

/// How many times [`open`] reads the start and end of a file again because the file was written
/// meanwhile, before it scans the file as it is.
const MAX_REREADS: usize = 3;

/// What [`open`] reads of a file before it asks the store for its index.
struct Known {
    /// The file's content version, read before the rest: while it stays the same, the rest is the
    /// file's.
    version: Option<Vec<u8>>,
    format: Format,
    len: u64,
    /// The key of its index in a store. `None` without a content version.
    key: Option<String>,
}

impl Known {
    fn read<S: ByteSource + ?Sized>(src: &S) -> Result<Known> {
        let version = src.content_version();
        let (head, format) = read_head(src)?;
        let len = src.len();
        let key = version.as_deref().and_then(|version| index_store::key_of(src, len, &head, version));
        Ok(Known { version, format, len, key })
    }
}

/// The first bytes of a file (as many as it takes to tell its format) and the format they show.
fn read_head<S: ByteSource + ?Sized>(src: &S) -> Result<(Vec<u8>, Format)> {
    let mut head = vec![0u8; 64 * 1024];
    let n = read_some(src, 0, &mut head)?;
    head.truncate(n);
    let format = sniff(&head).ok_or(Error::NotMpeg)?;
    Ok((head, format))
}

/// Build the index of a file of `format` by reading all of it. A change to what this gives for the
/// same bytes raises the version of the saved form (`MAGIC` in [`index_store`]).
fn scan<S: ByteSource + ?Sized>(src: &S, format: Format) -> Result<File> {
    match format {
        Format::Ts { packet_size, sync_offset } => ts::scan(src, packet_size, sync_offset),
        Format::Ps { mpeg1 } => ps::scan(src, mpeg1),
    }
}

/// Unwraps the 33-bit PTS/DTS of ONE stream into an i64 timeline. Values are absolute, not
/// relative to the first one: the first timestamp comes back unchanged, every later wrap adds
/// 2^33, and a timestamp from just before a wrap that arrives after it (B pictures, slightly
/// out-of-order audio) is mapped below the wrap (negative if the stream started after it).
/// Keep one `Unwrap` per clock: the streams of a program share one.
#[derive(Default, Clone, Copy)]
pub(crate) struct Unwrap {
    last: Option<i64>,
    base: i64,
}

impl Unwrap {
    const WRAP: i64 = 1 << 33;
    /// 1 minute at 90 kHz: how close to the wrap point a pre-wrap timestamp must be.
    const NEAR_WRAP: i64 = 90_000 * 60;
    /// Start a stream-local unwrapper at a value already aligned to its program's clock epoch.
    pub fn aligned(raw: i64, value: i64) -> Self {
        Self { last: Some(value), base: value.saturating_sub(raw) }
    }
    /// Advance a program-level epoch anchor to a stream that has progressed farther.
    pub fn observe(&mut self, stream: Self) {
        if stream.last > self.last {
            *self = stream;
        }
    }
    pub fn unwrap(&mut self, raw: i64) -> i64 {
        let mut v = raw.saturating_add(self.base);
        if let Some(l) = self.last {
            if v < l.saturating_sub(Self::WRAP / 2) {
                self.base = self.base.saturating_add(Self::WRAP);
                v = v.saturating_add(Self::WRAP);
            } else if v > l.saturating_add(Self::WRAP / 2) && raw >= Self::WRAP - Self::NEAR_WRAP && l < self.base.saturating_add(Self::NEAR_WRAP) {
                // a timestamp from before the wrap: it does not move the timeline. Before the
                // first wrap and after later wraps this applies only right at the boundary; any
                // other forward jump is a new time base (spliced capture) and is followed.
                return v.saturating_sub(Self::WRAP);
            }
        }
        self.last = Some(v);
        v
    }
}

/// Unwraps the 27 MHz clock reference (PCR/SCR: 33-bit base × 300 + 9-bit extension) of one
/// clock into an i64 timeline and keeps the smallest and largest value seen.
#[derive(Default, Clone, Copy)]
pub(crate) struct ClockRange {
    last: Option<i64>,
    base: i64,
    range: Option<(i64, i64)>,
}

impl ClockRange {
    /// 33-bit base × 300 wraps at 2^33·300.
    const WRAP: i64 = (1 << 33) * 300;
    /// The (min, max) of the unwrapped values so far.
    pub fn range(&self) -> Option<(i64, i64)> {
        self.range
    }
    pub fn push(&mut self, raw: i64) {
        let mut v = raw.saturating_add(self.base);
        if let Some(l) = self.last
            && v < l.saturating_sub(Self::WRAP / 2)
        {
            self.base = self.base.saturating_add(Self::WRAP);
            v = v.saturating_add(Self::WRAP);
        }
        self.last = Some(v);
        self.range = Some(self.range.map_or((v, v), |(a, b)| (a.min(v), b.max(v))));
    }
}

#[cfg(test)]
mod hostile_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod work_tests;
