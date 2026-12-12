//! MPEG-2 program stream writer (ITU-T H.222.0 | ISO/IEC 13818-1 §2.5).
//!
//! [`Muxer`] writes one program stream to any [`Write`]: packs whose headers carry the system
//! clock reference (SCR) and program_mux_rate, the system header in the first pack, one PES
//! packet per pack, and the program end code. It carries MPEG-1 and MPEG-2 video, MPEG audio,
//! and the private stream 1 sub-streams of DVD-Video: AC-3, DTS, LPCM and sub-pictures, each
//! with its sub-stream id and header. Packs are a fixed size (2048 bytes, a DVD-Video sector,
//! by default) filled with padding packets or stuffing bytes, or any size up to a limit.
//!
//! A frame can carry a pack the caller fills ([`Frame::pack_before`]), such as a DVD-Video
//! navigation pack, and [`PackInfo`] records say where each pack landed. The navigation data itself
//! is not written.
//!
//! # Multiplexing model
//!
//! Frames are written in decoding order: a stream's DTS never goes back (for video it goes forward
//! with every frame), and a frame is at most [`Config::max_delay`] behind the largest DTS written
//! before it. The writer holds frames until later frames cannot change the packs before them, and
//! chooses each pack with the decoder model of H.222.0 §2.5.2: bytes enter the decoder at the mux
//! rate from each pack's SCR, the PES payload of a stream id goes to its buffer of
//! [`Stream::buffer_size`] bytes, and an access unit leaves its buffer at its DTS. Of the packets
//! that can be sent next, the one whose first access unit decodes first goes, unless the one that
//! can start first fits before it and leaves the packets that decode before its own in time. Every
//! pack written keeps these:
//!
//! - each SCR is at least the previous one plus the time the previous pack takes at the mux rate,
//!   and at most 0.7 s after it (padding packs fill longer gaps, ending when the next pack starts);
//! - every access unit is in its buffer by its DTS, and none of its bytes arrives more than
//!   `max_delay` (at most one second) before it;
//! - no buffer holds more than its size, counting a packet's bytes from its SCR; a private stream
//!   1 sub-stream header leaves the buffer with the last access unit of its packet;
//! - every picture and sub-picture unit has its timestamps in the packet where it starts (for a
//!   picture, the packet with the first byte of its picture start code, §2.4.3.7);
//! - an audio frame shares a packet's PTS only when it follows the frames before it without a gap
//!   (its PTS is theirs plus their durations, from the frame headers), and the coded PTSs of an
//!   audio stream are at most 0.7 s apart when its frames are.
//!
//! The packs are chosen one at a time, so when the writer cannot meet the model,
//! [`Error::Late`] comes back and that pack is not written; at the very limit of the mux rate
//! that can happen although another order of packs would fit. The packets of caller packs only
//! take their time at the mux rate.
//!
//! The names here ([`Codec`], [`Stream`], [`Config`], [`Error`]) are this writer's own and differ
//! from the transport stream writer's in [`super`].

mod bytes;
mod model;
mod schedule;

use std::collections::VecDeque;
use std::fmt;
use std::io::{self, Write};

pub use crate::mpegts::LpcmFormat;

use bytes::{Entry, PACK_HEADER, PADDING_FIXED, SystemHeader};
use model::Buffer;

/// Timestamp ticks per second (90 kHz).
pub const TICKS_PER_SECOND: u32 = 90_000;
/// System clock ticks (27 MHz) per timestamp tick.
const CLOCK_PER_TICK: i64 = 300;
/// The pack size of DVD-Video: one 2048-byte sector per pack.
pub const DVD_PACK_SIZE: u32 = 2048;
/// Smallest pack size.
pub const MIN_PACK_SIZE: u32 = 512;
/// Largest pack size.
pub const MAX_PACK_SIZE: u32 = 65_536;
/// Largest program_mux_rate, in units of 50 bytes per second (a 22-bit field).
pub const MAX_MUX_RATE: u32 = 0x3F_FFFF;
/// Largest [`Config::max_delay`]: one second, the longest time a byte may wait in a decoder's
/// input buffer (H.222.0 §2.5.2.3).
pub const MAX_DELAY: u32 = 90_000;
/// Smallest [`Config::max_delay`]: 10 ms.
pub const MIN_DELAY: u32 = 900;
/// Largest interval between the SCRs of successive packs: 0.7 s at 27 MHz (§2.7.1). Longer gaps
/// in the data are filled with padding packs.
pub const MAX_SCR_INTERVAL: i64 = 18_900_000;
/// Largest interval between the presentation timestamps coded for a stream: 0.7 s in 90 kHz
/// ticks (§2.7.4).
pub const MAX_PTS_INTERVAL: i64 = 63_000;
/// Largest timestamp a frame may carry, 2^48 ticks (almost 100 years). Timestamps are written
/// modulo 2^33.
pub const MAX_TIMESTAMP: i64 = 1 << 48;
/// How far a frame's DTS may be ahead of the largest DTS so far: ten minutes. Each 0.7 s of a gap
/// in the timeline costs a padding pack.
pub const MAX_TIMESTAMP_JUMP: i64 = 600 * 90_000;
/// Most frame bytes the writer holds before it can send them.
pub const MAX_QUEUED_BYTES: usize = 256 << 20;
/// The default input buffer size for video: the largest VBV buffer of MPEG-2 Main Profile at
/// Main Level (1 835 008 bits) and 1/750 s of its 15 Mbit/s for PES headers (H.222.0 §2.5.2.4),
/// rounded up to whole kilobytes.
pub const DEFAULT_VIDEO_BUFFER: u32 = 232_448;
/// The default input buffer size for MPEG audio: the bound of a constrained system parameter
/// stream (§2.7.9).
pub const DEFAULT_AUDIO_BUFFER: u32 = 4_096;
/// The default size of the input buffer that all private stream 1 sub-streams share: room for
/// the largest DVD-Video sub-picture unit (53 220 bytes) and audio frames.
pub const DEFAULT_PRIVATE_BUFFER: u32 = 65_536;

/// Errors from writing a program stream.
#[non_exhaustive]
#[derive(Debug)]
pub enum Error {
    /// Writing the output failed.
    Io(io::Error),
    /// The configuration or the stream list is not valid.
    Config(String),
    /// There is no stream with this index.
    NoSuchStream(usize),
    /// The frame has no bytes.
    EmptyFrame,
    /// The frame is not in the form its codec needs.
    BadFrame(&'static str),
    /// The frame is larger than its stream's input buffer allows.
    FrameTooLarge {
        /// Bytes in the frame (for LPCM, in one LPCM frame).
        size: usize,
        /// Most bytes it may have.
        limit: usize,
    },
    /// The frame's timestamps are not valid.
    Timestamp(&'static str),
    /// The pack a frame carries for the caller is not valid.
    BadPack(&'static str),
    /// The writer already holds [`MAX_QUEUED_BYTES`] of frames it cannot send yet.
    QueueFull,
    /// At the mux rate, the writer cannot get the frame of stream `stream` with this DTS to the
    /// decoder by its decoding time (or the frames before it fill its buffer). The pack is not
    /// written, and the writer cannot go past it.
    Late {
        /// The stream index.
        stream: usize,
        /// The frame's decoding time, 90 kHz.
        dts: i64,
    },
    /// An earlier write to the output failed, so the output may end inside a pack: the writer
    /// writes nothing more.
    OutputFailed,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Io(e) => write!(f, "I/O: {e}"),
            Error::Config(s) => write!(f, "program stream settings: {s}"),
            Error::NoSuchStream(i) => write!(f, "no stream {i}"),
            Error::EmptyFrame => write!(f, "the frame is empty"),
            Error::BadFrame(s) | Error::Timestamp(s) => write!(f, "{s}"),
            Error::FrameTooLarge { size, limit } => write!(f, "the frame is {size} bytes; its buffer allows {limit}"),
            Error::BadPack(s) => write!(f, "the caller's pack: {s}"),
            Error::QueueFull => write!(f, "{MAX_QUEUED_BYTES} bytes of frames are waiting; the timestamps do not let them out"),
            Error::Late { stream, dts } => {
                write!(f, "stream {stream}: the frame with DTS {dts} cannot reach the decoder in time at this mux rate")
            }
            Error::OutputFailed => write!(f, "an earlier write to the output failed"),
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

/// Result alias for the program stream writer.
pub type Result<T> = std::result::Result<T, Error>;

/// What an elementary stream carries. Each frame passed in is one access unit.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Codec {
    /// MPEG-1 video pictures (ISO/IEC 11172-2) from their first start code; stream id 0xE0 to
    /// 0xEF.
    Mpeg1Video,
    /// MPEG-2 video pictures from their first start code (a sequence and GOP header before an I
    /// picture belong to it); stream id 0xE0 to 0xEF.
    Mpeg2Video,
    /// MPEG-1 or MPEG-2 audio frames, layers I to III; stream id 0xC0 to 0xDF.
    MpegAudio,
    /// AC-3 sync frames, one per call; private stream 1, sub-stream 0x80 to 0x87.
    Ac3,
    /// DTS core frames (sync word 0x7FFE8001), one per call; private stream 1, sub-stream 0x88 to
    /// 0x8F.
    Dts,
    /// DVD-Video LPCM samples, big-endian and grouped as DVD-Video stores them, any whole number
    /// of 1/600 s frames per call; private stream 1, sub-stream 0xA0 to 0xA7. 16, 20 or 24 bits,
    /// 48 or 96 kHz, 1 to 8 channels.
    Lpcm(LpcmFormat),
    /// DVD-Video sub-picture units, one per call, each starting with its own size; private stream
    /// 1, sub-stream 0x20 to 0x3F.
    Subpicture,
}

impl Codec {
    /// How many streams of this codec a program stream can hold, numbered from 0.
    pub fn max_streams(self) -> u8 {
        match self {
            Codec::Mpeg1Video | Codec::Mpeg2Video => 16,
            Codec::MpegAudio | Codec::Subpicture => 32,
            Codec::Ac3 | Codec::Dts | Codec::Lpcm(_) => 8,
        }
    }

    /// The stream carries pictures.
    pub fn is_video(self) -> bool {
        matches!(self, Codec::Mpeg1Video | Codec::Mpeg2Video)
    }

    /// The stream carries sound: MPEG audio, or AC-3, DTS or LPCM in private stream 1.
    fn is_audio(self) -> bool {
        matches!(self, Codec::MpegAudio | Codec::Ac3 | Codec::Dts | Codec::Lpcm(_))
    }

    /// At most one access unit starts in a PES packet, so each has its timestamps (video and
    /// sub-pictures); audio packets may start several.
    fn one_unit_per_packet(self) -> bool {
        matches!(self, Codec::Mpeg1Video | Codec::Mpeg2Video | Codec::Subpicture)
    }

    /// Bytes of an LPCM frame (1/600 s), and of the sample group a packet never splits.
    fn lpcm_sizes(self) -> Option<(usize, usize)> {
        let Codec::Lpcm(f) = self else { return None };
        let frame = f.sample_rate / 600 * f.channels * f.bits / 8;
        // 20- and 24-bit samples are stored in pairs (DVD-Video LPCM), so a packet keeps pairs
        Some((frame as usize, (2 * f.channels * f.bits / 8) as usize))
    }

    fn check(self) -> std::result::Result<(), String> {
        if let Codec::Lpcm(f) = self {
            if !matches!(f.bits, 16 | 20 | 24) {
                return Err(format!("LPCM with {} bits per sample; 16, 20 and 24 are supported", f.bits));
            }
            if !matches!(f.sample_rate, 48_000 | 96_000) {
                return Err(format!("LPCM at {} Hz; 48 and 96 kHz are supported", f.sample_rate));
            }
            if !(1..=8).contains(&f.channels) {
                return Err(format!("LPCM with {} channels; 1 to 8 are supported", f.channels));
            }
        }
        Ok(())
    }
}

/// One elementary stream.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stream {
    /// What it carries.
    pub codec: Codec,
    /// Its number among the streams of its codec, from 0 to [`Codec::max_streams`] minus 1:
    /// video stream 0 has stream id 0xE0, MPEG audio stream 1 has 0xC1, AC-3 stream 2 is
    /// sub-stream 0x82.
    pub number: u8,
    /// The size BS_n of its input buffer in the decoder model, in bytes, rounded down to whole
    /// kilobytes (128-byte units for MPEG audio) when it is written. The sub-streams of private
    /// stream 1 share one buffer and must give the same size.
    pub buffer_size: u32,
}

impl Stream {
    /// Stream `number` of `codec`, with the default buffer size: [`DEFAULT_VIDEO_BUFFER`],
    /// [`DEFAULT_AUDIO_BUFFER`] or [`DEFAULT_PRIVATE_BUFFER`].
    pub fn new(codec: Codec, number: u8) -> Self {
        let buffer_size = match codec {
            Codec::Mpeg1Video | Codec::Mpeg2Video => DEFAULT_VIDEO_BUFFER,
            Codec::MpegAudio => DEFAULT_AUDIO_BUFFER,
            _ => DEFAULT_PRIVATE_BUFFER,
        };
        Self { codec, number, buffer_size }
    }

    /// The same stream with another buffer size.
    pub fn with_buffer_size(mut self, bytes: u32) -> Self {
        self.buffer_size = bytes;
        self
    }

    /// The PES stream_id: 0xE0 + number for video, 0xC0 + number for MPEG audio, 0xBD (private
    /// stream 1) for the others.
    pub fn stream_id(&self) -> u8 {
        match self.codec {
            Codec::Mpeg1Video | Codec::Mpeg2Video => 0xE0 | (self.number & 0x0F),
            Codec::MpegAudio => 0xC0 | (self.number & 0x1F),
            _ => 0xBD,
        }
    }

    /// The private stream 1 sub-stream id: 0x80 + number for AC-3, 0x88 + number for DTS, 0xA0 +
    /// number for LPCM, 0x20 + number for sub-pictures.
    pub fn sub_stream_id(&self) -> Option<u8> {
        match self.codec {
            Codec::Ac3 => Some(0x80 | (self.number & 7)),
            Codec::Dts => Some(0x88 | (self.number & 7)),
            Codec::Lpcm(_) => Some(0xA0 | (self.number & 7)),
            Codec::Subpicture => Some(0x20 | (self.number & 0x1F)),
            _ => None,
        }
    }

    /// Bytes of the sub-stream header at the start of each PES payload: the sub-stream id, and
    /// for audio the frame count and first access unit pointer, and for LPCM three format bytes.
    fn sub_header_len(&self) -> usize {
        match self.codec {
            Codec::Ac3 | Codec::Dts => 4,
            Codec::Lpcm(_) => 7,
            Codec::Subpicture => 1,
            _ => 0,
        }
    }
}

/// A buffer size bound in the system header.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BufferBound {
    /// The stream id it applies to: 0xB8 for all MPEG audio streams, 0xB9 for all video streams,
    /// or one stream id, 0xBD or 0xBF to 0xFE (0xBF for the private stream 2 packets of caller
    /// packs).
    pub stream_id: u8,
    /// The bound in bytes, rounded up to whole kilobytes (128-byte units for audio) when it is
    /// written. It must be at least the buffer size of every stream it applies to.
    pub size: u32,
}

/// How big packs are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PackSize {
    /// Every pack is exactly this many bytes, [`MIN_PACK_SIZE`] to [`MAX_PACK_SIZE`]: a padding
    /// packet or stuffing bytes fill what the data does not. [`DVD_PACK_SIZE`] for DVD-Video.
    Fixed(u32),
    /// Packs are at most this many bytes, [`MIN_PACK_SIZE`] to [`MAX_PACK_SIZE`], and end where
    /// their packet ends.
    Max(u32),
}

impl PackSize {
    fn bytes(self) -> u32 {
        match self {
            PackSize::Fixed(n) | PackSize::Max(n) => n,
        }
    }
}

/// Rate, pack and decoder model settings.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Config {
    /// program_mux_rate, the rate the decoder receives each pack at, in units of 50 bytes per
    /// second, 1 to [`MAX_MUX_RATE`]; also the system header's rate_bound. A pack must arrive
    /// within 0.7 s, so the rate is at least the pack size divided by 35.
    pub mux_rate: u32,
    /// The pack size.
    pub pack_size: PackSize,
    /// The longest time, in 90 kHz ticks, a byte waits in the decoder's input buffer before it is
    /// decoded, [`MIN_DELAY`] to [`MAX_DELAY`]. A frame may also arrive at most this far behind
    /// the largest DTS written before it.
    pub max_delay: u32,
    /// The buffer bounds of the system header. `None` writes one per stream id, from the streams'
    /// buffer sizes. A list must cover every stream id exactly once, by its own id or by 0xB8 /
    /// 0xB9, and list the other stream ids caller packs carry (such as 0xBF).
    pub bounds: Option<Vec<BufferBound>>,
    /// system_audio_lock_flag: the audio sampling rates are locked to the system clock.
    pub audio_lock: bool,
    /// system_video_lock_flag: the video frame rates are locked to the system clock.
    pub video_lock: bool,
    /// End the stream with the program end code (4 bytes after the last pack).
    pub end_code: bool,
    /// Keep a [`PackInfo`] for every pack, for [`Muxer::take_packs`] and
    /// [`Muxer::finish_with_packs`].
    pub record_packs: bool,
}

impl Default for Config {
    /// 10.08 Mbit/s (mux rate 25 200), 2048-byte packs, 0.7 s of buffering, bounds from the
    /// streams, no lock flags, the end code, and no pack records.
    fn default() -> Self {
        Self {
            mux_rate: 25_200,
            pack_size: PackSize::Fixed(DVD_PACK_SIZE),
            max_delay: 63_000,
            bounds: None,
            audio_lock: false,
            video_lock: false,
            end_code: true,
            record_packs: false,
        }
    }
}

/// A pack the caller fills, written right before the first pack of a frame: for example the
/// navigation pack that starts each DVD-Video VOBU.
#[derive(Clone, Copy, Debug)]
pub struct CallerPack<'a> {
    /// Write the system header after the pack header.
    pub system_header: bool,
    /// The packets after the pack header (and system header): whole PES-style packets, each
    /// `00 00 01`, a stream id and a 16-bit length. Their stream ids are 0xBC, 0xBE (padding,
    /// all bytes 0xFF), 0xFF, or 0xBF or 0xF0 to 0xFE when [`Config::bounds`] lists them (0xBF
    /// for DVD navigation): never private stream 1 or an audio or video stream id, whose
    /// buffers and the system header's audio_bound and video_bound the writer keeps for its own
    /// streams. With [`PackSize::Fixed`] they fill the pack exactly
    /// ([`Muxer::caller_pack_room`]).
    pub data: &'a [u8],
}

/// One frame to write.
#[derive(Clone, Copy, Debug)]
pub struct Frame<'a> {
    /// The coded frame (for LPCM, whole 1/600 s frames of samples).
    pub data: &'a [u8],
    /// Presentation time, 90 kHz ticks, 0 to [`MAX_TIMESTAMP`].
    pub pts: i64,
    /// Decoding time, 90 kHz ticks; `None` when it equals `pts`. Never after `pts`, never before
    /// the stream's previous DTS (for video, always after it), and at most
    /// [`Config::max_delay`] behind the largest DTS written before.
    pub dts: Option<i64>,
    /// A pack written right before the frame's first pack. The frame then starts a new PES
    /// packet: the stream's previous packet ends with the frame before it.
    pub pack_before: Option<CallerPack<'a>>,
}

/// What a pack holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PackContent {
    /// A PES packet of stream `stream` (an index into the stream list). It holds bytes of the
    /// stream's frames `first_frame` to `last_frame` (counted from 0, in the order they were
    /// written); `starts_with_frame` is set when its first byte is the first byte of
    /// `first_frame`.
    Stream {
        /// The stream index.
        stream: usize,
        /// The frame its first byte belongs to.
        first_frame: u64,
        /// The frame its last byte belongs to.
        last_frame: u64,
        /// Its first byte starts `first_frame`.
        starts_with_frame: bool,
    },
    /// The caller's pack of frame `frame` of stream `stream`.
    Caller {
        /// The stream index.
        stream: usize,
        /// The frame it was written before.
        frame: u64,
    },
    /// Padding only: a pack that keeps the SCRs within 0.7 s of each other, or the system header
    /// when the stream would otherwise start with a caller pack without one.
    Padding,
}

/// Where a pack landed, kept when [`Config::record_packs`] is set.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PackInfo {
    /// Byte offset of the pack in the output.
    pub offset: u64,
    /// Bytes in the pack.
    pub size: u32,
    /// Its SCR, 27 MHz (before the modulo 2^33 × 300 of the written field).
    pub scr: i64,
    /// What it holds.
    pub content: PackContent,
}

/// Counts of what has been written.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stats {
    /// Packs written.
    pub packs: u64,
    /// Bytes written, the end code included.
    pub bytes: u64,
    /// Frames taken by [`Muxer::write_frame`].
    pub frames: u64,
    /// Packs of padding only.
    pub padding_packs: u64,
    /// Caller packs.
    pub caller_packs: u64,
}

/// A caller pack held with its frame.
struct HeldPack {
    system_header: bool,
    data: Vec<u8>,
}

/// An access unit waiting to be sent.
struct Unit {
    data: Vec<u8>,
    /// Bytes already in packets.
    sent: usize,
    pts: i64,
    dts: i64,
    /// The samples of an audio frame and its sampling rate, when its header gives them.
    duration: Option<(u32, u32)>,
    /// The caller's frame it comes from, and whether it is that frame's first unit.
    frame: u64,
    frame_start: bool,
    /// Access units of the stream before it (LPCM frame numbers).
    number: u64,
    /// Where its timestamps apply: the picture start code of a picture (H.222.0 §2.4.3.7), the
    /// first byte of other units.
    anchor: usize,
    pack_before: Option<HeldPack>,
}

struct StreamState {
    stream: Stream,
    /// Index into the buffers.
    buffer: usize,
    queue: VecDeque<Unit>,
    last_dts: Option<i64>,
    frames: u64,
    units: u64,
}

/// Writes one program stream.
pub struct Muxer<W: Write> {
    out: W,
    mux_rate: u32,
    pack_size: PackSize,
    max_delay: u32,
    end_code: bool,
    record_packs: bool,
    streams: Vec<StreamState>,
    buffers: Vec<Buffer>,
    system_header: Vec<u8>,
    /// Stream ids caller packs may carry.
    caller_ids: Vec<u8>,
    /// The pack being built, allocated once.
    pack: Vec<u8>,
    /// SCR and size of the last pack.
    last: Option<(i64, usize)>,
    max_dts: Option<i64>,
    queued: usize,
    finishing: bool,
    /// A write to the output failed.
    failed: bool,
    stats: Stats,
    packs: Vec<PackInfo>,
}

/// The P-STD buffer scale and size fields for `bytes`: 128-byte units for audio stream ids
/// (0xB8, 0xC0 to 0xDF), 1024-byte units for the others; rounded up when `up`.
fn buffer_units(stream_id: u8, bytes: u32, up: bool) -> std::result::Result<(bool, u16), String> {
    let kilobytes = !matches!(stream_id, 0xB8 | 0xC0..=0xDF);
    let unit = if kilobytes { 1024 } else { 128 };
    let units = if up { bytes.div_ceil(unit) } else { bytes / unit };
    match u16::try_from(units) {
        Ok(u @ 1..=8191) => Ok((kilobytes, u)),
        _ => Err(format!("a buffer of {bytes} bytes for stream id 0x{stream_id:02X} is outside 1 to 8191 units of {unit} bytes")),
    }
}

/// The system header entries `cfg` asks for, checked against the streams' buffers.
fn bound_entries(cfg: &Config, buffers: &[Buffer]) -> std::result::Result<Vec<Entry>, String> {
    let Some(bounds) = &cfg.bounds else {
        return Ok(buffers.iter().map(|b| Entry { stream_id: b.stream_id, kilobytes: b.kilobytes, units: b.units }).collect());
    };
    let mut entries = Vec::with_capacity(bounds.len());
    for (i, b) in bounds.iter().enumerate() {
        if !matches!(b.stream_id, 0xB8 | 0xB9 | 0xBD | 0xBF..=0xFE) {
            return Err(format!("a buffer bound for stream id 0x{:02X}: only 0xB8, 0xB9, 0xBD and 0xBF to 0xFE have one", b.stream_id));
        }
        if bounds[..i].iter().any(|o| o.stream_id == b.stream_id) {
            return Err(format!("two buffer bounds for stream id 0x{:02X}", b.stream_id));
        }
        let (kilobytes, units) = buffer_units(b.stream_id, b.size, true)?;
        entries.push(Entry { stream_id: b.stream_id, kilobytes, units });
    }
    for buf in buffers {
        let group = match buf.stream_id {
            0xC0..=0xDF => Some(0xB8),
            0xE0..=0xEF => Some(0xB9),
            _ => None,
        };
        let covering: Vec<&Entry> = entries.iter().filter(|e| e.stream_id == buf.stream_id || Some(e.stream_id) == group).collect();
        let [e] = covering.as_slice() else {
            return Err(format!("the buffer bounds must cover stream id 0x{:02X} exactly once", buf.stream_id));
        };
        let bound = u64::from(e.units) * if e.kilobytes { 1024 } else { 128 };
        if bound < buf.size {
            return Err(format!("the buffer bound of stream id 0x{:02X} is below its buffer size of {} bytes", buf.stream_id, buf.size));
        }
    }
    Ok(entries)
}

impl<W: Write> Muxer<W> {
    /// A writer of `streams` to `out`. Nothing is written until frames can be sent.
    pub fn new(out: W, cfg: Config, streams: &[Stream]) -> Result<Self> {
        if streams.is_empty() {
            return Err(Error::Config("a program stream needs at least one stream".into()));
        }
        let size = cfg.pack_size.bytes();
        if !(MIN_PACK_SIZE..=MAX_PACK_SIZE).contains(&size) {
            return Err(Error::Config(format!("a pack size of {size} bytes is outside {MIN_PACK_SIZE} to {MAX_PACK_SIZE}")));
        }
        if !(1..=MAX_MUX_RATE).contains(&cfg.mux_rate) {
            return Err(Error::Config(format!("a mux rate of {} is outside 1 to {MAX_MUX_RATE}", cfg.mux_rate)));
        }
        if !(MIN_DELAY..=MAX_DELAY).contains(&cfg.max_delay) {
            return Err(Error::Config(format!("a buffering delay of {} ticks is outside {MIN_DELAY} to {MAX_DELAY}", cfg.max_delay)));
        }
        let (states, buffers) = Self::stream_states(streams)?;
        let entries = bound_entries(&cfg, &buffers).map_err(Error::Config)?;
        // H.222.0 §2.5.3.6 bounds the MPEG audio streams; the AC-3, DTS and LPCM streams count too,
        // which keeps the field an upper bound and tells a reader how many audio decoders the
        // program needs (at most 32, the field's range)
        let count = |f: fn(Codec) -> bool| streams.iter().filter(|s| f(s.codec)).count().min(32) as u8;
        let system_header = bytes::system_header(&SystemHeader {
            rate_bound: cfg.mux_rate,
            audio_bound: count(Codec::is_audio),
            video_bound: count(Codec::is_video),
            audio_lock: cfg.audio_lock,
            video_lock: cfg.video_lock,
            entries: &entries,
        });
        let mut m = Self {
            out,
            mux_rate: cfg.mux_rate,
            pack_size: cfg.pack_size,
            max_delay: cfg.max_delay,
            end_code: cfg.end_code,
            record_packs: cfg.record_packs,
            streams: states,
            buffers,
            caller_ids: Vec::new(),
            system_header,
            pack: Vec::with_capacity(size as usize),
            last: None,
            max_dts: None,
            queued: 0,
            finishing: false,
            failed: false,
            stats: Stats::default(),
            packs: Vec::new(),
        };
        // a pack must arrive within the longest SCR interval
        if m.ticks(size as usize) > MAX_SCR_INTERVAL {
            return Err(Error::Config(format!("at a mux rate of {}, a {size}-byte pack takes longer than 0.7 s", cfg.mux_rate)));
        }
        m.caller_ids = [0xBC, 0xBE, 0xFF]
            .into_iter()
            .chain(entries.iter().map(|e| e.stream_id).filter(|&id| id >= 0xBF && !matches!(id, 0xC0..=0xEF)))
            .collect();
        Ok(m)
    }

    fn stream_states(streams: &[Stream]) -> Result<(Vec<StreamState>, Vec<Buffer>)> {
        let mut buffers: Vec<Buffer> = Vec::new();
        let mut states = Vec::with_capacity(streams.len());
        for (i, s) in streams.iter().enumerate() {
            s.codec.check().map_err(Error::Config)?;
            if s.number >= s.codec.max_streams() {
                return Err(Error::Config(format!("{:?} stream {}: the number is 0 to {}", s.codec, s.number, s.codec.max_streams() - 1)));
            }
            if streams[..i].iter().any(|o| o.stream_id() == s.stream_id() && o.sub_stream_id() == s.sub_stream_id()) {
                return Err(Error::Config(format!("stream id 0x{:02X} {:?} is used twice", s.stream_id(), s.sub_stream_id())));
            }
            let (kilobytes, units) = buffer_units(s.stream_id(), s.buffer_size, false).map_err(Error::Config)?;
            let size = u64::from(units) * if kilobytes { 1024 } else { 128 };
            let buffer = match buffers.iter().position(|b| b.stream_id == s.stream_id()) {
                Some(b) => {
                    if buffers[b].size != size {
                        return Err(Error::Config("the private stream 1 sub-streams share one buffer: give them the same buffer size".into()));
                    }
                    b
                }
                None => {
                    buffers.push(Buffer::new(s.stream_id(), size, kilobytes, units));
                    buffers.len() - 1
                }
            };
            states.push(StreamState { stream: *s, buffer, queue: VecDeque::new(), last_dts: None, frames: 0, units: 0 });
        }
        Ok((states, buffers))
    }

    /// What has been written so far.
    pub fn stats(&self) -> Stats {
        self.stats
    }

    /// The output.
    pub fn get_ref(&self) -> &W {
        &self.out
    }

    /// The system header the writer puts in the first pack and in caller packs that ask for it.
    pub fn system_header(&self) -> &[u8] {
        &self.system_header
    }

    /// The bytes a caller pack's [`CallerPack::data`] has: exactly this many with
    /// [`PackSize::Fixed`], at most this many with [`PackSize::Max`].
    pub fn caller_pack_room(&self, system_header: bool) -> usize {
        self.room(system_header)
    }

    /// The records of the packs written since the last call, when [`Config::record_packs`] is
    /// set. Call it now and then: the records of a long stream add up.
    pub fn take_packs(&mut self) -> Vec<PackInfo> {
        std::mem::take(&mut self.packs)
    }

    /// Takes one frame of stream `index` (an index into the list given to [`Muxer::new`]) and
    /// writes the packs that can be decided. The frame is checked before it is taken; an error
    /// from sending earlier frames ([`Error::Late`], [`Error::Io`]) can also come back here. After
    /// an [`Error::Io`], every call returns [`Error::OutputFailed`].
    pub fn write_frame(&mut self, index: usize, frame: &Frame<'_>) -> Result<()> {
        if self.failed {
            return Err(Error::OutputFailed);
        }
        self.check_frame(index, frame)?;
        self.queue_frame(index, frame);
        self.pump()
    }

    /// Sends everything held, writes the end code when [`Config::end_code`] is set, flushes and
    /// returns the output. A stream without frames is still one pack with the system header.
    pub fn finish(self) -> Result<W> {
        self.finish_with_packs().map(|(out, _)| out)
    }

    /// [`Muxer::finish`], also returning the records of the packs written since the last
    /// [`Muxer::take_packs`] (none unless [`Config::record_packs`] is set).
    pub fn finish_with_packs(mut self) -> Result<(W, Vec<PackInfo>)> {
        if self.failed {
            return Err(Error::OutputFailed);
        }
        self.finishing = true;
        self.pump()?;
        if self.streams.iter().any(|s| !s.queue.is_empty()) {
            return Err(Error::Config("frames are left that could not be packed".into()));
        }
        if self.last.is_none() {
            self.write_padding(0, true)?;
        }
        if self.end_code {
            self.out.write_all(&bytes::END_CODE)?;
            self.stats.bytes += bytes::END_CODE.len() as u64;
        }
        self.out.flush()?;
        Ok((self.out, self.packs))
    }

    /// 27 MHz ticks for `n` bytes at the mux rate, rounded up.
    fn ticks(&self, n: usize) -> i64 {
        ((n as u64).saturating_mul(540_000).div_ceil(u64::from(self.mux_rate))) as i64
    }

    /// Bytes of a pack after its pack header (and system header).
    fn room(&self, system_header: bool) -> usize {
        (self.pack_size.bytes() as usize).saturating_sub(PACK_HEADER + if system_header { self.system_header.len() } else { 0 })
    }

    fn check_frame(&self, index: usize, frame: &Frame<'_>) -> Result<()> {
        let st = self.streams.get(index).ok_or(Error::NoSuchStream(index))?;
        if frame.data.is_empty() {
            return Err(Error::EmptyFrame);
        }
        self.check_timestamps(st, frame)?;
        check_data(st.stream.codec, frame.data)?;
        let buffer = self.buffers.get(st.buffer).map_or(0, |b| b.size as usize);
        let unit = st.stream.codec.lpcm_sizes().map_or(frame.data.len(), |(frame_bytes, _)| frame_bytes);
        let limit = buffer.saturating_sub(st.stream.sub_header_len());
        if unit > limit {
            return Err(Error::FrameTooLarge { size: unit, limit });
        }
        if let Some(p) = &frame.pack_before {
            self.check_caller_pack(p)?;
        }
        let held = frame.data.len() + frame.pack_before.map_or(0, |p| p.data.len());
        if self.queued.saturating_add(held) > MAX_QUEUED_BYTES {
            return Err(Error::QueueFull);
        }
        Ok(())
    }

    fn check_timestamps(&self, st: &StreamState, frame: &Frame<'_>) -> Result<()> {
        let dts = frame.dts.unwrap_or(frame.pts);
        if dts < 0 || frame.pts > MAX_TIMESTAMP {
            return Err(Error::Timestamp("a timestamp is outside 0 to MAX_TIMESTAMP"));
        }
        if dts > frame.pts {
            return Err(Error::Timestamp("the decoding time is after the presentation time"));
        }
        if let Some(l) = st.last_dts {
            if dts < l {
                return Err(Error::Timestamp("the decoding time is before the stream's previous one"));
            }
            if dts == l && st.stream.codec.is_video() {
                return Err(Error::Timestamp("a video frame's decoding time must be after the stream's previous one"));
            }
        }
        if let Some(m) = self.max_dts {
            if dts < m - i64::from(self.max_delay) {
                return Err(Error::Timestamp("the decoding time is more than max_delay behind the largest one written"));
            }
            if dts > m + MAX_TIMESTAMP_JUMP {
                return Err(Error::Timestamp("the decoding time jumps more than ten minutes ahead"));
            }
        }
        if self.last.is_some() && dts * CLOCK_PER_TICK < self.next_scr() {
            return Err(Error::Timestamp("the decoding time is behind the program stream clock"));
        }
        Ok(())
    }

    /// A caller pack's packets: whole, with allowed stream ids, filling the room, and padding
    /// packets of 0xFF bytes (H.222.0 §2.4.3.7, padding_byte).
    fn check_caller_pack(&self, p: &CallerPack<'_>) -> Result<()> {
        let room = self.room(p.system_header);
        let fits = match self.pack_size {
            PackSize::Fixed(_) => p.data.len() == room,
            PackSize::Max(_) => p.data.len() <= room,
        };
        if !fits {
            return Err(Error::BadPack("its packets do not fill the room the pack size leaves"));
        }
        let mut rest = p.data;
        while !rest.is_empty() {
            let [0, 0, 1, id, hi, lo, ..] = *rest else { return Err(Error::BadPack("a packet does not start with a start code and length")) };
            if !self.caller_ids.contains(&id) {
                return Err(Error::BadPack("a packet's stream id is audio, video or private stream 1, or has no buffer bound"));
            }
            let len = PADDING_FIXED + usize::from(u16::from_be_bytes([hi, lo]));
            let payload = rest.get(PADDING_FIXED..len).ok_or(Error::BadPack("a packet runs past the end of the pack"))?;
            if id == 0xBE && payload.iter().any(|&b| b != 0xFF) {
                return Err(Error::BadPack("a padding packet holds bytes other than 0xFF"));
            }
            rest = rest.get(len..).unwrap_or_default();
        }
        Ok(())
    }

    fn queue_frame(&mut self, index: usize, frame: &Frame<'_>) {
        let Some(st) = self.streams.get_mut(index) else { return };
        let dts = frame.dts.unwrap_or(frame.pts);
        let mut pack_before = frame.pack_before.map(|p| HeldPack { system_header: p.system_header, data: p.data.to_vec() });
        let held = pack_before.as_ref().map_or(0, |p| p.data.len());
        let size = st.stream.codec.lpcm_sizes().map_or(frame.data.len(), |(frame_bytes, _)| frame_bytes);
        let anchor = if st.stream.codec.is_video() { frame.data.windows(4).position(|w| w == [0, 0, 1, 0]).unwrap_or(0) } else { 0 };
        let duration = frame_samples(st.stream.codec, frame.data);
        let mut last = dts;
        for (k, chunk) in frame.data.chunks(size).enumerate() {
            // LPCM frames are 1/600 s, 150 ticks
            let step = 150 * k as i64;
            last = dts + step;
            st.queue.push_back(Unit {
                data: chunk.to_vec(),
                sent: 0,
                pts: frame.pts + step,
                dts: last,
                duration,
                frame: st.frames,
                frame_start: k == 0,
                number: st.units,
                anchor,
                pack_before: pack_before.take(),
            });
            st.units += 1;
        }
        st.frames += 1;
        st.last_dts = Some(last);
        self.max_dts = Some(self.max_dts.map_or(last, |m| m.max(last)));
        self.queued += frame.data.len() + held;
        self.stats.frames += 1;
    }
}

/// The samples in an audio frame and its sampling rate, from its header: MPEG-1 and MPEG-2 audio
/// (ISO/IEC 11172-3 §2.4.2.3, ISO/IEC 13818-3), AC-3 (ATSC A/52 §5.3.1 and §5.4.1, bsid 8 or
/// below), DTS core (ETSI TS 102 114 §5.3.1) and LPCM (one 1/600 s frame); `None` for anything
/// else.
fn frame_samples(codec: Codec, data: &[u8]) -> Option<(u32, u32)> {
    match codec {
        Codec::MpegAudio => {
            let (b1, b2) = (*data.get(1)?, *data.get(2)?);
            // version: 3 is MPEG-1, 2 MPEG-2 at half the rates; 0 (MPEG-2.5) is not ISO's
            let mpeg1 = match (b1 >> 3) & 3 {
                3 => true,
                2 => false,
                _ => return None,
            };
            let rate = [44_100, 48_000, 32_000].get(usize::from((b2 >> 2) & 3))? >> u32::from(!mpeg1);
            let samples = match (b1 >> 1) & 3 {
                3 => 384,
                1 if !mpeg1 => 576,
                1 | 2 => 1152,
                _ => return None,
            };
            Some((samples, rate))
        }
        Codec::Ac3 => {
            let rate = *[48_000, 44_100, 32_000].get(usize::from(data.get(4)? >> 6))?;
            (data.get(5)? >> 3 <= 8).then_some((1536, rate))
        }
        Codec::Dts => {
            let blocks = u32::from(data.get(4)? & 1) << 6 | u32::from(data.get(5)? >> 2);
            let rate = match (data.get(8)? >> 2) & 0x0F {
                1 => 8_000,
                2 => 16_000,
                3 => 32_000,
                6 => 11_025,
                7 => 22_050,
                8 => 44_100,
                11 => 12_000,
                12 => 24_000,
                13 => 48_000,
                _ => return None,
            };
            (blocks >= 5).then_some(((blocks + 1) * 32, rate))
        }
        Codec::Lpcm(f) => Some((f.sample_rate / 600, f.sample_rate)),
        _ => None,
    }
}

/// Checks that `data` is a frame of `codec`.
fn check_data(codec: Codec, data: &[u8]) -> Result<()> {
    match codec {
        Codec::Mpeg1Video | Codec::Mpeg2Video => {
            if !data.starts_with(&[0, 0, 1]) {
                return Err(Error::BadFrame("an MPEG video frame must start with a start code"));
            }
        }
        Codec::MpegAudio => match data {
            // version 1 and layer 0 are reserved
            [0xFF, b, ..] if b & 0xE0 == 0xE0 && (b >> 3) & 3 != 1 && (b >> 1) & 3 != 0 => {}
            _ => return Err(Error::BadFrame("an MPEG audio frame must start with its sync word, a version and a layer")),
        },
        Codec::Ac3 => {
            if !data.starts_with(&[0x0B, 0x77]) {
                return Err(Error::BadFrame("an AC-3 frame must start with its sync word"));
            }
        }
        Codec::Dts => {
            if !data.starts_with(&[0x7F, 0xFE, 0x80, 0x01]) {
                return Err(Error::BadFrame("a DTS frame must start with the core sync word 0x7FFE8001"));
            }
        }
        Codec::Lpcm(_) => {
            let (frame, _) = codec.lpcm_sizes().unwrap_or((1, 1));
            if !data.len().is_multiple_of(frame) {
                return Err(Error::BadFrame("LPCM samples come in whole 1/600 s frames"));
            }
        }
        Codec::Subpicture => match data {
            [a, b, _, _, ..] if usize::from(u16::from_be_bytes([*a, *b])) == data.len() => {}
            _ => return Err(Error::BadFrame("a sub-picture unit starts with its own size")),
        },
    }
    Ok(())
}
