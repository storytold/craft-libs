//! Clean-room AVI demuxer and muxer ([`AviWriter`]), written from Microsoft's published AVI RIFF
//! file reference and the OpenDML AVI File Format Extensions 1.02.
//!
//! [`open`] reads the `hdrl` header list (`avih`, and per stream `strh` / `strf` / `strn` /
//! `indx`) of the first `RIFF AVI ` and builds a per-stream table of [`Chunk`]s from the best index
//! the file has: the OpenDML super index (`indx` → `ix##` standard indexes, which also cover the
//! `RIFF AVIX` extensions of files past 1 GB), else the AVI 1.0 `idx1` (plus a scan of any `AVIX`
//! extension it cannot see), else a scan of the `movi` lists. Frame data is read on demand with
//! [`AviFile::read_chunk`]. Truncated files (a recording cut off) open with what is there.
//! Writers that put more than 4 GB in one `RIFF AVI ` without OpenDML (the 32-bit `RIFF` and
//! `movi` sizes and `idx1` offsets wrapped) are read whole: see [`unwrap_size`].
//!
//! Every size and count comes from the file and is treated as hostile: reads are bounded by the
//! file length, tables by the number of chunks the file could hold, and nesting by a fixed depth.
//!
//! No dependencies beyond `std`, no `unsafe`, builds for `wasm32-unknown-unknown`.
//!
//! From FilmCraft's `filmcraft-avi` (storytold/filmcraft@4bec22b). Public items keep their names.
//! `ByteSource` is the crate's one source trait, and [`Error::Io`] holds the `io::Error`.

#![warn(missing_docs)]

#[cfg(feature = "mpegts")]
mod framed_audio;
mod mux;
#[cfg(test)]
mod mux_tests;
#[cfg(test)]
mod tests;

#[cfg(feature = "mpegts")]
pub use framed_audio::{FramedAudioPacket, framed_audio_packets};
pub use mux::{AudioSpec, AudioTiming, AviWriter, MuxOptions, StreamSpec, VideoSpec};

pub use crate::source::{ByteSource, ReadSeekSource};

use std::collections::HashSet;
use std::io;

/// Errors from reading an AVI file.
#[non_exhaustive]
#[derive(Debug)]
pub enum Error {
    /// Not an AVI file (no `RIFF` … `AVI ` header).
    NotAvi,
    /// A read failed.
    Io(io::Error),
    /// Structurally invalid data.
    Invalid(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::NotAvi => f.write_str("not an AVI file"),
            Error::Io(e) => write!(f, "I/O error: {e}"),
            Error::Invalid(e) => write!(f, "invalid AVI: {e}"),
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

/// Whether `head` starts like an AVI file: `RIFF`, a size, `AVI `.
pub fn sniff(head: &[u8]) -> bool {
    head.get(..4) == Some(b"RIFF") && head.get(8..12) == Some(b"AVI ")
}

/// `avih`: the main header (frame period, flags, frame count, size).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MainHeader {
    /// `dwMicroSecPerFrame`: the frame period in microseconds.
    pub micro_sec_per_frame: u32,
    /// `dwFlags` (`AVIF_HASINDEX` 0x10, `AVIF_ISINTERLEAVED` 0x100…).
    pub flags: u32,
    /// `dwTotalFrames` (of the first RIFF only in an OpenDML file).
    pub total_frames: u32,
    /// `dwStreams`: the stream count the header declares.
    pub streams: u32,
    /// Picture width in pixels.
    pub width: u32,
    /// Picture height in pixels.
    pub height: u32,
}

/// What a stream carries (`fccType` of its `strh`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StreamKind {
    /// `vids`.
    Video,
    /// `auds`.
    Audio,
    /// Text, MIDI or anything else (`fccType`).
    Other([u8; 4]),
}

/// `strf` of a video stream: a `BITMAPINFOHEADER`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BitmapInfo {
    /// `biWidth` in pixels.
    pub width: i32,
    /// Positive: rows stored bottom-up (uncompressed RGB); negative: top-down.
    pub height: i32,
    /// `biBitCount`: bits per pixel.
    pub bit_count: u16,
    /// `biCompression` as four bytes: a FourCC (`MJPG`, `H264`, `YUY2`…) or 0 / 3 (`BI_RGB`,
    /// `BI_BITFIELDS`) in little-endian.
    pub compression: [u8; 4],
    /// `biSizeImage`: bytes of one uncompressed picture, often 0.
    pub size_image: u32,
    /// `biClrUsed`: explicit colour-table length, or zero for the depth's default.
    pub colors_used: u32,
    /// Bytes after the 40-byte header (codec setup, palette).
    pub extra: Vec<u8>,
}

impl BitmapInfo {
    /// Uncompressed RGB (`BI_RGB` / `BI_BITFIELDS`).
    pub fn is_rgb(&self) -> bool {
        matches!(u32::from_le_bytes(self.compression), 0 | 3)
    }

    /// The 8-bit Windows colour table as RGB triplets, when the complete declared table is present.
    pub fn palette(&self) -> Option<[u8; 768]> {
        let count = self.palette_entry_count()?;
        let table = self.extra.get(..count.checked_mul(4)?)?;
        let mut palette = [0; 768];
        for (i, entry) in table.as_chunks::<4>().0.iter().enumerate() {
            palette[i * 3] = entry[2];
            palette[i * 3 + 1] = entry[1];
            palette[i * 3 + 2] = entry[0];
        }
        Some(palette)
    }

    fn palette_entry_count(&self) -> Option<usize> {
        if self.bit_count == 0 || self.bit_count > 8 {
            return None;
        }
        let default = 1usize.checked_shl(u32::from(self.bit_count))?;
        Some(if self.colors_used == 0 { default } else { usize::try_from(self.colors_used).ok()? }.min(256))
    }
}

/// `strf` of an audio stream: a `WAVEFORMATEX` (`WAVEFORMATEXTENSIBLE` is resolved to its sub-format).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WaveFormat {
    /// 1 PCM, 3 IEEE float, 0x50 MPEG audio, 0x55 MP3, 0x2000 AC-3, 0xFF AAC…
    pub format_tag: u16,
    /// `nChannels`.
    pub channels: u16,
    /// `nSamplesPerSec`.
    pub sample_rate: u32,
    /// `nAvgBytesPerSec`.
    pub avg_bytes_per_sec: u32,
    /// `nBlockAlign`: bytes per sample frame for PCM.
    pub block_align: u16,
    /// `wBitsPerSample`.
    pub bits_per_sample: u16,
    /// `cbSize` bytes after the 18-byte header.
    pub extra: Vec<u8>,
}

/// One stored frame or audio chunk.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Chunk {
    /// Offset of the data (after the 8-byte chunk header).
    pub offset: u64,
    /// Bytes of data.
    pub size: u32,
    /// A key frame (always true for audio and when the index does not say).
    pub key: bool,
}

/// Where the chunk tables came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IndexSource {
    /// OpenDML `indx` super index and `ix##` standard indexes.
    OpenDml,
    /// The AVI 1.0 `idx1` (plus a scan of the `AVIX` extensions).
    Idx1,
    /// No usable index: the `movi` lists were scanned (key frames unknown).
    Scan,
}

/// One stream: its `strl` headers and its chunk table.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stream {
    /// What the stream carries.
    pub kind: StreamKind,
    /// `fccHandler`.
    pub handler: [u8; 4],
    /// Time base: `rate / scale` units per second (frames per second for video).
    pub scale: u32,
    /// See `scale`.
    pub rate: u32,
    /// Start time in `scale / rate` units.
    pub start: u32,
    /// Length in `scale / rate` units.
    pub length: u32,
    /// Bytes per sample for fixed-size samples (PCM block align), 0 when samples vary.
    pub sample_size: u32,
    /// `strf` of a video stream.
    pub video: Option<BitmapInfo>,
    /// `strf` of an audio stream.
    pub audio: Option<WaveFormat>,
    /// `strn`.
    pub name: Option<String>,
    /// The stored frames or audio chunks, in file order.
    pub chunks: Vec<Chunk>,
    /// Whether [`Chunk::key`] comes from an index (a scan cannot tell).
    pub keyframes_known: bool,
    /// The OpenDML super index entries (offsets of the `ix##` chunks).
    super_index: Vec<u64>,
    /// Offset and prefix length of the first OpenDML video properties header in this stream.
    vprp: Option<(u64, usize)>,
}

/// How the NAL units of an H.264 or HEVC stream are framed ([`Stream::nal_framing`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NalFraming {
    /// Start codes (Annex B). With `header_sets`, the bytes after the format header are parameter
    /// sets in Annex B, which a decoder needs before the first chunk: the chunks need not repeat
    /// them.
    AnnexB {
        /// The stream header carries parameter sets.
        header_sets: bool,
    },
    /// Length prefixes of this many bytes (1 to 4): the bytes after the format header are an
    /// `avcC` / `hvcC` record, as in a stream copied from MP4 as it is.
    LengthPrefixed(usize),
}

impl Stream {
    /// Pixel width to height from this video stream's OpenDML `vprp` header, reduced to lowest terms.
    ///
    /// Pass the source used to open the file. This reads at most 32 bytes and propagates
    /// [`io::ErrorKind::WouldBlock`] so a caller can retry. Missing, unreadable or unusable
    /// optional metadata gives `None`, leaving the choice of a default to the player.
    pub fn pixel_aspect_ratio<S: ByteSource + ?Sized>(&self, src: &S) -> io::Result<Option<(u32, u32)>> {
        let (Some(video), Some((at, len))) = (&self.video, self.vprp) else { return Ok(None) };
        let mut header = [0; 32];
        if let Err(e) = src.read_at(at, &mut header[..len]) {
            return if e.kind() == io::ErrorKind::WouldBlock { Err(e) } else { Ok(None) };
        }
        Ok(vprp_par(&header[..len], video.width.unsigned_abs(), video.height.unsigned_abs()))
    }

    /// How the chunks of an H.264 or HEVC stream frame their NAL units, from the bytes after the
    /// format header (`BitmapInfo::extra`); `None` for any other stream. A record (first byte 1)
    /// gives the length-prefix size it declares, start codes mean parameter sets in Annex B, and
    /// anything else leaves the stream as Annex B with its sets in band.
    pub fn nal_framing(&self) -> Option<NalFraming> {
        let extra = &self.video.as_ref()?.extra;
        // lengthSizeMinusOne: byte 4 of an avcC record, byte 21 of an hvcC record
        let size_at = match self.codec_params().codec {
            crate::CodecId::H264 => 4,
            crate::CodecId::Hevc => 21,
            _ => return None,
        };
        Some(if extra.first() == Some(&1) {
            NalFraming::LengthPrefixed(extra.get(size_at).map_or(4, |b| usize::from(b & 3) + 1))
        } else {
            NalFraming::AnnexB { header_sets: extra.starts_with(&[0, 0, 1]) || extra.starts_with(&[0, 0, 0, 1]) }
        })
    }

    /// What a decoder needs for this stream, in the container-neutral form the codec crates take.
    ///
    /// The codec comes from `biCompression` (video) or the format tag (audio). `tag` is the video
    /// FourCC as stored. `extradata` is the bytes after the format header as stored. For H.264
    /// and HEVC that is one of three things, which [`Stream::nal_framing`] tells apart: nothing
    /// (the parameter sets are in the chunks), Annex B parameter sets (a file written with global
    /// headers), or an `avcC` / `hvcC` record (a stream copied from MP4, whose chunks are then
    /// length-prefixed). Uncompressed video is [`CodecId::Unknown`]
    /// with its FourCC (or `BI_RGB` / `BI_BITFIELDS`) in `tag`; see [`BitmapInfo`] for its layout.
    ///
    /// [`CodecId::Unknown`]: crate::CodecId::Unknown
    pub fn codec_params(&self) -> crate::CodecParams {
        use crate::CodecId as Id;
        if let Some(b) = &self.video {
            let mut f = b.compression;
            f.make_ascii_uppercase();
            let id = match &f {
                b"MJPG" | b"AVRN" | b"LJPG" | b"JPGL" | b"DMB1" | b"JPEG" | b"MJPA" => Id::Mjpeg,
                b"H264" | b"X264" | b"AVC1" | b"DAVC" | b"VSSH" => Id::H264,
                b"HEVC" | b"H265" | b"HEV1" | b"HVC1" | b"X265" => Id::Hevc,
                b"DIVX" | b"DX50" | b"XVID" | b"FMP4" | b"MP4V" | b"M4S2" | b"3IV2" => Id::Mpeg4Video,
                b"MPG2" | b"MPEG" | b"MPG1" => Id::Mpeg2Video,
                b"FFV1" => Id::Ffv1,
                b"VP80" => Id::Vp8,
                b"VP90" => Id::Vp9,
                b"AV01" => Id::Av1,
                [b'A', b'P', b'C' | b'4', _] => Id::ProRes,
                b"AVDN" | b"AVDH" => Id::Dnxhd,
                b"CVID" => Id::Cinepak,
                _ => Id::Unknown,
            };
            let palette = if id == Id::Cinepak { b.palette() } else { None };
            let mut extradata = b.extra.clone();
            if let Some(count) = palette.as_ref().and_then(|_| b.palette_entry_count()) {
                let table_bytes = count.checked_mul(4).unwrap_or(extradata.len());
                extradata.drain(..table_bytes.min(extradata.len()));
            }
            let mut params = crate::CodecParams::new(id)
                .with_tag(b.compression)
                .with_extradata(extradata)
                .with_size(b.width.unsigned_abs(), b.height.unsigned_abs());
            if let Some(palette) = palette {
                params = params.with_palette(palette);
            }
            return params;
        }
        let Some(w) = &self.audio else { return crate::CodecParams::new(Id::Unknown) };
        let bits = w.bits_per_sample;
        let (id, pcm) = match w.format_tag {
            // 8-bit PCM is unsigned, as in WAV
            1 => (Id::Pcm, Some(crate::PcmFormat::int(bits, bits > 8, false))),
            3 => (Id::Pcm, Some(crate::PcmFormat::float(bits, false))),
            2 | 0x11 => (Id::Adpcm, None),
            6 => (Id::ALaw, None),
            7 => (Id::MuLaw, None),
            0x50 => (Id::Mp2, None),
            0x55 => (Id::Mp3, None),
            0xFF | 0x1610 => (Id::Aac, None),
            0x2000 => (Id::Ac3, None),
            0x566F | 0x6750 | 0x6751 => (Id::Vorbis, None),
            0xF1AC => (Id::Flac, None),
            _ => (Id::Unknown, None),
        };
        let mut p = crate::CodecParams::new(id).with_extradata(w.extra.clone()).with_sample_rate(w.sample_rate).with_channels(w.channels);
        p.pcm = pcm;
        p
    }

    /// Stream index of a `movi` chunk id (`00dc`, `01wb`…): its first two characters.
    fn number(id: &[u8; 4]) -> Option<usize> {
        // ffmpeg-style writers number streams in decimal ("10dc" = 10), Video for Windows in hex
        // ("0adc" = 10): a hex letter means hex, two decimal digits mean decimal
        let [a, b, ..] = *id;
        let radix = if [a, b].iter().any(|c| matches!(c, b'a'..=b'f' | b'A'..=b'F')) { 16 } else { 10 };
        let d = |c: u8| (c as char).to_digit(radix).map(|v| v as usize);
        Some(d(a)? * radix as usize + d(b)?)
    }
}

/// An opened AVI file: headers and per-stream chunk tables.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AviFile {
    /// `avih`.
    pub header: MainHeader,
    /// The streams, in `strl` order (at most 64).
    pub streams: Vec<Stream>,
    /// Which index the chunk tables came from.
    pub index: IndexSource,
}

/// Options for [`open_with`] (tests reach the fallback indexes with them).
#[derive(Clone, Copy, Debug, Default)]
pub struct OpenOptions {
    /// Do not use the OpenDML index.
    pub ignore_odml: bool,
    /// Do not use `idx1`.
    pub ignore_idx1: bool,
}

/// Headers larger than this are refused (a real `hdrl` is a few kilobytes).
const MAX_HEADER: u64 = 16 << 20;
/// Total OpenDML standard-index bytes accepted while opening one file. This bounds hostile
/// repeated index references without constraining practical large-file indexes.
const MAX_ODML_INDEX_BYTES: u64 = 64 << 20;
/// Streams beyond this are ignored.
const MAX_STREAMS: usize = 64;
/// `LIST rec ` inside `movi` nests once; deeper is refused.
const MAX_DEPTH: u32 = 3;

fn read<S: ByteSource + ?Sized>(src: &S, at: u64, n: u64) -> Result<Vec<u8>> {
    let end = at.checked_add(n).filter(|e| *e <= src.len()).ok_or_else(|| Error::Invalid(format!("{n} bytes at {at} run past the end")))?;
    let len = usize::try_from(end - at).map_err(|_| Error::Invalid("chunk too large".into()))?;
    let mut buf = vec![0; len];
    src.read_at(at, &mut buf)?;
    Ok(buf)
}

fn fourcc(b: &[u8], at: usize) -> [u8; 4] {
    let mut f = [0; 4];
    if let Some(s) = b.get(at..at + 4) {
        f.copy_from_slice(s);
    }
    f
}

fn le16(b: &[u8], at: usize) -> u16 {
    b.get(at..at + 2).map_or(0, |s| u16::from_le_bytes([s[0], s[1]]))
}

fn le32(b: &[u8], at: usize) -> u32 {
    b.get(at..at + 4).map_or(0, |s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

fn le64(b: &[u8], at: usize) -> u64 {
    u64::from(le32(b, at)) | (u64::from(le32(b, at + 4)) << 32)
}

/// A chunk header at `at`: (id, size, data offset). The size is clamped to the file (a truncated
/// recording keeps what is there).
fn header_at<S: ByteSource + ?Sized>(src: &S, at: u64) -> Result<([u8; 4], u64, u64)> {
    let h = read(src, at, 8)?;
    let data = at + 8;
    let size = u64::from(le32(&h, 4)).min(src.len().saturating_sub(data));
    Ok((fourcc(&h, 0), size, data))
}

/// 2^32: where a 32-bit size or offset wraps.
const WRAP: u64 = 1 << 32;
/// `avih` flag: the index gives the playback order, which may differ from the file order.
const AVIF_MUSTUSEINDEX: u32 = 0x20;
/// A wrapped list size is looked for up to this many times 4 GB past its stated end (256 GB).
const MAX_WRAPS: u64 = 64;

/// Whether a chunk could start at `at` (or `[.., to)` ends there): its id is four letters,
/// digits or spaces, as every RIFF id is, its size fits before `to`, and where it ends either
/// `to` is or the next id looks like one too. Stray frame data passes rarely (the first id about
/// once in 270, both about once in 70 000).
fn chunk_starts<S: ByteSource + ?Sized>(src: &S, at: u64, to: u64) -> bool {
    let id_at = |at: u64| {
        at.checked_add(8).is_some_and(|e| e <= to) && read(src, at, 4).is_ok_and(|id| id.iter().all(|c| c.is_ascii_alphanumeric() || *c == b' '))
    };
    if at == to {
        return true;
    }
    if !id_at(at) {
        return false;
    }
    let Ok(h) = read(src, at, 8) else { return false };
    let size = u64::from(le32(&h, 4));
    let end = at + 8 + size + (size & 1);
    end == to || (end == to + 1 && size & 1 == 1) || (end < to && id_at(end))
}

/// The real size of the file's first `RIFF` or of a `movi` list whose data starts at `data`
/// inside `[.., to)`; any other chunk keeps its size (a header list never holds 4 GB, and the
/// wrapped `movi` header after it must not make it look wrapped). A writer that puts more than
/// 4 GB in one `RIFF AVI ` without OpenDML (Godot's movie maker, for one) stores the sizes modulo
/// 2^32, so the stated end falls in the middle of frame data: then the size is the stated one
/// plus the fewest multiples of 2^32 that end where a chunk starts (the `movi` list's end is the
/// `idx1` after it). A first `RIFF` whose stated end is no chunk and that has room for a wrap
/// runs to the end of the file, where nothing else could be (some writers also miscount its size
/// by a few bytes). A size whose stated end is a chunk is kept: files under 4 GB, and OpenDML
/// files whose `RIFF AVIX` extensions follow, read as before.
fn unwrap_size<S: ByteSource + ?Sized>(src: &S, id: &[u8; 4], data: u64, size: u64, to: u64) -> u64 {
    let room = to.saturating_sub(data);
    if room < size.saturating_add(WRAP) {
        return size;
    }
    let first_riff = id == b"RIFF" && data == 8;
    let movi = !first_riff && id == b"LIST" && read(src, data, 4).is_ok_and(|t| t == b"movi");
    // the list ends at the parent's end or at a chunk that is no stream's data, index or `rec `
    // list (`idx1`, `JUNK`, a `RIFF AVIX`): frames of equal size can put another frame where a
    // wrapped size ends
    let frame = |id: &[u8]| id.starts_with(b"ix") || id == b"LISTrec " || Stream::number(&fourcc(id, 0)).is_some();
    let ends_at = |size: u64| {
        let at = data + size + (size & 1);
        chunk_starts(src, at, to) && !(at < to && read(src, at, 12).is_ok_and(|h| frame(&[&h[..4], &h[8..]].concat())))
    };
    if !first_riff && !movi || ends_at(size) {
        return size;
    }
    for real in (1..=MAX_WRAPS).map(|k| size + k * WRAP).take_while(|&real| real <= room) {
        if ends_at(real) {
            return real;
        }
    }
    if first_riff { room } else { size }
}

/// Iterate the chunks of `[from, to)`: (id, size, data offset). Stops at the first unreadable
/// header; every step moves forward, so it ends. A child's size is clamped to its parent's end,
/// so lists never reach past their container: overlapping `movi` or `rec ` lists would otherwise
/// each scan (and record) the same physical chunks again. Wrapped list sizes are unwrapped
/// ([`unwrap_size`]).
fn children<S: ByteSource + ?Sized>(src: &S, from: u64, to: u64) -> Vec<([u8; 4], u64, u64)> {
    let mut out = Vec::new();
    let mut at = from;
    while at.checked_add(8).is_some_and(|e| e <= to) {
        let Ok((id, size, data)) = header_at(src, at) else { break };
        let size = unwrap_size(src, &id, data, size, to).min(to.saturating_sub(data));
        out.push((id, size, data));
        // chunks are padded to an even size
        let Some(next) = data.checked_add(size).and_then(|e| e.checked_add(size & 1)) else { break };
        if next <= at {
            break;
        }
        at = next;
    }
    out
}

/// Open an AVI file.
pub fn open<S: ByteSource + ?Sized>(src: &S) -> Result<AviFile> {
    open_with(src, OpenOptions::default())
}

/// Open an AVI file, skipping the indexes `opts` names.
pub fn open_with<S: ByteSource + ?Sized>(src: &S, opts: OpenOptions) -> Result<AviFile> {
    let head = read(src, 0, 12.min(src.len())).map_err(|_| Error::NotAvi)?;
    if !sniff(&head) {
        return Err(Error::NotAvi);
    }
    // the RIFF forms: the first `AVI `, then any `AVIX` extensions (OpenDML)
    let mut hdrl = None;
    let mut movis: Vec<(u64, u64, u64)> = Vec::new(); // (position of the `movi` id, data start, data end)
    let mut idx1 = None;
    for (id, size, data) in children(src, 0, src.len()) {
        if id != *b"RIFF" || size < 4 {
            continue;
        }
        let end = data + size;
        let form = fourcc(&read(src, data, 4)?, 0);
        if form != *b"AVI " && form != *b"AVIX" {
            continue;
        }
        for (cid, csize, cdata) in children(src, data + 4, end) {
            match &cid {
                b"LIST" if csize >= 4 => {
                    let ltype = fourcc(&read(src, cdata, 4)?, 0);
                    if ltype == *b"hdrl" && hdrl.is_none() && form == *b"AVI " {
                        hdrl = Some((cdata + 4, cdata + csize));
                    } else if ltype == *b"movi" {
                        movis.push((cdata, cdata + 4, cdata + csize));
                    }
                }
                b"idx1" if form == *b"AVI " => idx1 = Some((cdata, csize)),
                _ => {}
            }
        }
    }
    let (hfrom, hto) = hdrl.ok_or_else(|| Error::Invalid("no hdrl header list".into()))?;
    if hto - hfrom > MAX_HEADER {
        return Err(Error::Invalid("header list too large".into()));
    }
    let (header, mut streams) = parse_hdrl(src, hfrom, hto)?;
    if streams.is_empty() {
        return Err(Error::Invalid("no streams".into()));
    }
    // chunk tables from the best index
    let odml = !opts.ignore_odml && streams.iter().any(|s| !s.super_index.is_empty());
    let index = if odml && read_odml(src, &mut streams) {
        IndexSource::OpenDml
    } else if let (false, Some((at, size)), Some(first)) = (opts.ignore_idx1, idx1, movis.first()) {
        clear(&mut streams);
        read_idx1(src, &mut streams, at, size, (first.0, first.2), header.flags);
        if streams.iter().all(|s| s.chunks.is_empty()) {
            scan_all(src, &mut streams, &movis)
        } else {
            scan_missing(src, &mut streams, first);
            // idx1 only covers the first RIFF: the AVIX extensions are scanned
            for &(_, from, to) in movis.iter().skip(1) {
                scan(src, &mut streams, &|_| true, from, to, 0);
            }
            IndexSource::Idx1
        }
    } else {
        scan_all(src, &mut streams, &movis)
    };
    Ok(AviFile { header, streams, index })
}

/// A stream that declares data (`length`) but that `idx1` left without a single chunk while
/// others have theirs (its entries damaged or missing) gets its chunks from a scan of the first
/// `movi` list (the one `idx1` covers), as a file without an index does, before the AVIX
/// extensions add theirs; its key frames are then unknown. The indexed streams keep their
/// tables, and a stream that declares no data is not looked for.
fn scan_missing<S: ByteSource + ?Sized>(src: &S, streams: &mut [Stream], &(_, from, to): &(u64, u64, u64)) {
    let missing: Vec<bool> = streams.iter().map(|s| s.chunks.is_empty() && s.length > 0).collect();
    if !missing.contains(&true) {
        return;
    }
    scan(src, streams, &|n| missing.get(n) == Some(&true), from, to, 0);
    for (s, _) in streams.iter_mut().zip(&missing).filter(|(_, m)| **m) {
        s.keyframes_known = false;
    }
}

fn clear(streams: &mut [Stream]) {
    for s in streams.iter_mut() {
        s.chunks.clear();
        s.keyframes_known = true;
    }
}

fn scan_all<S: ByteSource + ?Sized>(src: &S, streams: &mut [Stream], movis: &[(u64, u64, u64)]) -> IndexSource {
    clear(streams);
    for &(_, from, to) in movis {
        scan(src, streams, &|_| true, from, to, 0);
    }
    for s in streams.iter_mut() {
        s.keyframes_known = false;
    }
    IndexSource::Scan
}

fn parse_hdrl<S: ByteSource + ?Sized>(src: &S, from: u64, to: u64) -> Result<(MainHeader, Vec<Stream>)> {
    let mut header = MainHeader::default();
    let mut streams = Vec::new();
    for (id, size, data) in children(src, from, to) {
        match &id {
            b"avih" => {
                let b = read(src, data, size.min(64))?;
                header = MainHeader {
                    micro_sec_per_frame: le32(&b, 0),
                    flags: le32(&b, 12),
                    total_frames: le32(&b, 16),
                    streams: le32(&b, 24),
                    width: le32(&b, 32),
                    height: le32(&b, 36),
                };
            }
            b"LIST" if size >= 4 && streams.len() < MAX_STREAMS && fourcc(&read(src, data, 4)?, 0) == *b"strl" => {
                streams.push(parse_strl(src, data + 4, data + size)?);
            }
            _ => {}
        }
    }
    Ok((header, streams))
}

// Adapted from FilmCraft #5816 (mOqOm). OpenDML 1.02 stores the display aspect as two
// 16-bit terms. Each missing or zero frame dimension falls back to the bitmap header.
fn vprp_par(header: &[u8], width: u32, height: u32) -> Option<(u32, u32)> {
    let aspect = le32(header, 20);
    let (x, y) = (u64::from(aspect >> 16), u64::from(aspect & 0xffff));
    let (w, h) = (le32(header, 24), le32(header, 28));
    let n = x * u64::from(if h == 0 { height } else { h });
    let d = y * u64::from(if w == 0 { width } else { w });
    if n == 0 || d == 0 {
        return None;
    }
    let (mut a, mut b) = (n, d);
    while b != 0 {
        (a, b) = (b, a % b);
    }
    Some((u32::try_from(n / a).ok()?, u32::try_from(d / a).ok()?))
}

fn parse_strl<S: ByteSource + ?Sized>(src: &S, from: u64, to: u64) -> Result<Stream> {
    let mut s = Stream {
        kind: StreamKind::Other([0; 4]),
        handler: [0; 4],
        scale: 1,
        rate: 1,
        start: 0,
        length: 0,
        sample_size: 0,
        video: None,
        audio: None,
        name: None,
        chunks: Vec::new(),
        keyframes_known: true,
        super_index: Vec::new(),
        vprp: None,
    };
    let mut strf = None;
    for (id, size, data) in children(src, from, to) {
        match &id {
            b"strh" => {
                let b = read(src, data, size.min(64))?;
                s.kind = match &fourcc(&b, 0) {
                    b"vids" => StreamKind::Video,
                    b"auds" => StreamKind::Audio,
                    other => StreamKind::Other(*other),
                };
                s.handler = fourcc(&b, 4);
                s.scale = le32(&b, 20);
                s.rate = le32(&b, 24);
                s.start = le32(&b, 28);
                s.length = le32(&b, 32);
                s.sample_size = le32(&b, 44);
            }
            b"strf" => strf = Some(read(src, data, size.min(1 << 20))?),
            b"vprp" if s.vprp.is_none() => s.vprp = Some((data, size.min(32) as usize)),
            b"strn" => {
                let b = read(src, data, size.min(4096))?;
                let name = String::from_utf8_lossy(b.split(|&c| c == 0).next().unwrap_or_default()).trim().to_string();
                s.name = (!name.is_empty()).then_some(name);
            }
            b"indx" => s.super_index = super_index(&read(src, data, size.min(MAX_HEADER))?),
            _ => {}
        }
    }
    if let Some(b) = strf {
        match s.kind {
            StreamKind::Video => {
                s.video = Some(BitmapInfo {
                    width: le32(&b, 4) as i32,
                    height: le32(&b, 8) as i32,
                    bit_count: le16(&b, 14),
                    compression: fourcc(&b, 16),
                    size_image: le32(&b, 20),
                    colors_used: le32(&b, 32),
                    extra: b.get(40.min(b.len())..).unwrap_or_default().to_vec(),
                });
            }
            StreamKind::Audio => {
                let cb = usize::from(le16(&b, 16));
                let extra = b.get(18.min(b.len())..(18 + cb).min(b.len())).unwrap_or_default().to_vec();
                let mut tag = le16(&b, 0);
                // WAVE_FORMAT_EXTENSIBLE: the sub-format GUID starts with the real tag
                if tag == 0xFFFE && extra.len() >= 22 {
                    tag = le16(&extra, 6);
                }
                s.audio = Some(WaveFormat {
                    format_tag: tag,
                    channels: le16(&b, 2),
                    sample_rate: le32(&b, 4),
                    avg_bytes_per_sec: le32(&b, 8),
                    block_align: le16(&b, 12),
                    bits_per_sample: le16(&b, 14),
                    extra,
                });
            }
            StreamKind::Other(_) => {}
        }
    }
    if s.scale == 0 || s.rate == 0 {
        (s.scale, s.rate) = (1, 1);
    }
    Ok(s)
}

/// The `ix##` chunk offsets of an `indx` super index (`AVI_INDEX_OF_INDEXES`, 4 longs per entry).
fn super_index(b: &[u8]) -> Vec<u64> {
    let longs = usize::from(le16(b, 0));
    let (subtype, itype, n) = (b.get(2).copied().unwrap_or(0), b.get(3).copied().unwrap_or(0xFF), le32(b, 4) as usize);
    if itype != 0 || subtype != 0 || longs != 4 {
        return Vec::new();
    }
    // header 24 bytes, entries of 16: qwOffset, dwSize, dwDuration
    let n = n.min(b.len().saturating_sub(24) / 16);
    (0..n).map(|k| le64(b, 24 + k * 16)).filter(|&o| o > 0).collect()
}

/// Fill the chunk tables from the OpenDML standard indexes; false (tables cleared) when a stream
/// that has data lacks one or none could be read.
fn read_odml<S: ByteSource + ?Sized>(src: &S, streams: &mut [Stream]) -> bool {
    let entry_limit = src.len() / 8;
    let mut entries = 0u64;
    let mut index_bytes = 0u64;
    let mut seen = HashSet::new();
    for s in streams.iter_mut() {
        s.chunks.clear();
        s.keyframes_known = true;
        for &at in &s.super_index {
            // A super index can repeat an offset (even across streams). Read and process a
            // standard index once, rather than multiplying its work and allocations.
            if !seen.insert(at) {
                continue;
            }
            let Ok((id, size, data)) = header_at(src, at) else { continue };
            if &id[..2] != b"ix" {
                continue;
            }
            // Validate the fixed header before allocating the variable entry body.
            if size < 24 || index_bytes.checked_add(24).is_none_or(|n| n > MAX_ODML_INDEX_BYTES) {
                return false;
            }
            let Ok(header) = read(src, data, 24) else { continue };
            index_bytes += 24;
            let (longs, subtype, itype) = (usize::from(le16(&header, 0)), header.get(2).copied().unwrap_or(0), header.get(3).copied().unwrap_or(0));
            // AVI_INDEX_OF_CHUNKS; 2 longs per entry, or 3 for the field index (AVI_INDEX_2FIELD)
            if itype != 1 || !(longs == 2 && subtype == 0 || longs == 3 && subtype == 1) {
                continue;
            }
            let step = longs * 4;
            let n = u64::from(le32(&header, 4)).min(size.saturating_sub(24) / step as u64);
            let body = n.saturating_mul(step as u64);
            let Some(next_bytes) = index_bytes.checked_add(body) else { return false };
            let Some(next_entries) = entries.checked_add(n) else { return false };
            if next_bytes > MAX_ODML_INDEX_BYTES || next_entries > entry_limit {
                return false;
            }
            let Ok(b) = read(src, data, 24 + body) else { continue };
            index_bytes = next_bytes;
            entries = next_entries;
            let base = le64(&b, 12);
            let n = usize::try_from(n).unwrap_or(0);
            for k in 0..n {
                let e = 24 + k * step;
                let (off, raw) = (u64::from(le32(&b, e)), le32(&b, e + 4));
                let size = raw & 0x7FFF_FFFF;
                let Some(offset) = base.checked_add(off).filter(|o| o.checked_add(u64::from(size)).is_some_and(|end| end <= src.len())) else {
                    continue;
                };
                s.chunks.push(Chunk { offset, size, key: raw & 0x8000_0000 == 0 });
            }
        }
    }
    let ok =
        streams.iter().any(|s| !s.chunks.is_empty()) && streams.iter().all(|s| !s.super_index.is_empty() || matches!(s.kind, StreamKind::Other(_)));
    if !ok {
        clear(streams);
    }
    ok
}

/// Fill the chunk tables from `idx1` (16-byte entries: id, flags, offset, size). Offsets are
/// relative to the `movi` list's type id, or (some writers) absolute: the first entry decides.
/// When the `movi` list (`movi`, its type id, to `movi_end`) reaches more than 4 GB past the
/// offsets' base (one `RIFF` holding more than 4 GB, see [`unwrap_size`]), the 32-bit offsets have
/// wrapped. Each entry is then placed where a chunk of the `movi` list with its id starts (a
/// chunk boundary, found by walking the list, not matching bytes inside `JUNK` or frame data):
/// first where file order puts it (past the next 4 GB when its offset does not rise from the one
/// before, as no two chunks share an offset), else at the nearest other 4 GB step, so a stretch
/// of more than 4 GB without an entry and an index in playback order (`AVIF_MUSTUSEINDEX` in
/// `flags`, the main header's), which may step back, are placed right too. An entry that is no
/// chunk at any step is dropped, unless one of its steps lies past where the walk stopped
/// (damaged data): there it keeps the first such step, as nothing can be checked. Only a chunk
/// boundary costs a read, so a hostile index costs at most one read per entry and 4 GB step.
fn read_idx1<S: ByteSource + ?Sized>(src: &S, streams: &mut [Stream], at: u64, size: u64, (movi, movi_end): (u64, u64), flags: u32) {
    let Ok(b) = read(src, at, size.min(src.len() / 2)) else { return };
    let entries: Vec<&[u8]> = b.as_chunks::<16>().0.iter().map(|e| e.as_slice()).collect();
    let id_at = |pos: u64| read(src, pos, 4).ok().map(|v| fourcc(&v, 0));
    let first = entries.iter().find(|e| le32(e, 4) & 1 == 0);
    let relative = match first {
        Some(e) => {
            let (id, off) = (fourcc(e, 0), u64::from(le32(e, 8)));
            id_at(movi + off) == Some(id) || id_at(off) != Some(id)
        }
        None => true,
    };
    let base = if relative { movi } else { 0 };
    let wraps = (movi_end - base) / WRAP;
    // where the `movi` list's chunks start (in file order): a candidate offset must be one of
    // them, not four matching bytes inside another chunk's data
    let mut starts = Vec::new();
    let walked = if wraps > 0 { chunk_positions(src, movi + 4, movi_end, 0, &mut starts) } else { 0 };
    let file_order = flags & AVIF_MUSTUSEINDEX == 0;
    let (mut k, mut last) = (0u64, None);
    for e in entries {
        let (id, flags, low, len) = (fourcc(e, 0), le32(e, 4), le32(e, 8), le32(e, 12));
        // AVIIF_LIST entries (`rec ` lists) and palette changes carry no samples
        let sample = flags & 1 == 0 && &id[2..] != b"pc";
        if wraps > 0 {
            let at = |k: u64| base + k * WRAP + u64::from(low);
            // in file order no two chunks share an offset: one that does not rise has wrapped
            let guess = (k + u64::from(file_order && last.is_some_and(|last| low <= last))).min(wraps);
            let chunk_at = |pos: u64| starts.binary_search(&pos).is_ok() && id_at(pos) == Some(id);
            let steps = || std::iter::once(guess).chain(guess + 1..=wraps).chain((0..guess).rev());
            if !sample {
                k = guess;
            } else if let Some(found) = steps().find(|&k| chunk_at(at(k))).or_else(|| steps().find(|&k| (walked..movi_end).contains(&at(k)))) {
                k = found;
            } else {
                // no chunk of this id at any step of the walked list
                last = Some(low);
                k = guess;
                continue;
            }
        }
        last = Some(low);
        let off = k * WRAP + u64::from(low);
        if !sample {
            continue;
        }
        let Some(s) = Stream::number(&id).and_then(|n| streams.get_mut(n)) else { continue };
        let Some(offset) =
            base.checked_add(off).and_then(|o| o.checked_add(8)).filter(|o| o.checked_add(u64::from(len)).is_some_and(|end| end <= src.len()))
        else {
            continue;
        };
        s.chunks.push(Chunk { offset, size: len, key: flags & 0x10 != 0 || s.kind != StreamKind::Video });
    }
}

/// Append where each chunk of `[from, to)` starts, and those of the lists in it, in file order;
/// return where the walk stopped (`to`, or the first header it could not take).
/// Stops at the first header whose id is not four letters, digits or spaces (zeroed or damaged
/// data), so a hole costs one read, not one per 8 bytes.
fn chunk_positions<S: ByteSource + ?Sized>(src: &S, from: u64, to: u64, depth: u32, out: &mut Vec<u64>) -> u64 {
    if depth >= MAX_DEPTH {
        return from;
    }
    let mut at = from;
    while at.checked_add(8).is_some_and(|e| e <= to) {
        let Ok((id, size, data)) = header_at(src, at) else { break };
        if !id.iter().all(|c| c.is_ascii_alphanumeric() || *c == b' ') {
            break;
        }
        let size = size.min(to - data);
        out.push(at);
        if id == *b"LIST" && size >= 4 {
            chunk_positions(src, data + 4, data + size, depth + 1, out);
        }
        at = data + size + (size & 1);
    }
    at
}

/// Append the data chunks of a `movi` list (`[from, to)`) to the tables of the streams `want`
/// picks, in file order.
fn scan<S: ByteSource + ?Sized>(src: &S, streams: &mut [Stream], want: &dyn Fn(usize) -> bool, from: u64, to: u64, depth: u32) {
    if depth >= MAX_DEPTH {
        return;
    }
    for (id, size, data) in children(src, from, to) {
        if id == *b"LIST" {
            if size >= 4 {
                scan(src, streams, want, data + 4, data + size, depth + 1);
            }
            continue;
        }
        if &id[..2] == b"ix" || &id[2..] == b"pc" {
            continue;
        }
        if let Some(s) = Stream::number(&id).filter(|&n| want(n)).and_then(|n| streams.get_mut(n)) {
            s.chunks.push(Chunk { offset: data, size: u32::try_from(size).unwrap_or(u32::MAX), key: true });
        }
    }
}

impl AviFile {
    /// The bytes of chunk `i` of stream `stream`.
    pub fn read_chunk<S: ByteSource + ?Sized>(&self, src: &S, stream: usize, i: usize) -> Result<Vec<u8>> {
        let c = self.streams.get(stream).and_then(|s| s.chunks.get(i)).ok_or_else(|| Error::Invalid(format!("no chunk {i} in stream {stream}")))?;
        read(src, c.offset, u64::from(c.size))
    }

    /// `len` bytes of chunk `i` of stream `stream`, from `off` bytes into it (only those bytes are read).
    pub fn read_chunk_range<S: ByteSource + ?Sized>(&self, src: &S, stream: usize, i: usize, off: usize, len: usize) -> Result<Vec<u8>> {
        let c = self.streams.get(stream).and_then(|s| s.chunks.get(i)).ok_or_else(|| Error::Invalid(format!("no chunk {i} in stream {stream}")))?;
        let end = off
            .checked_add(len)
            .filter(|&e| e as u64 <= u64::from(c.size))
            .ok_or_else(|| Error::Invalid(format!("range outside chunk {i} of stream {stream}")))?;
        let at = c.offset.checked_add(off as u64).ok_or_else(|| Error::Invalid(format!("chunk {i} offset overflows")))?;
        read(src, at, (end - off) as u64)
    }
}
