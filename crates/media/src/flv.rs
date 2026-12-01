//! Classic FLV version 1 demuxer, written from Adobe's Flash Video File Format Specification
//! 10.1, Annex E. Supports one AVC video stream and one AAC audio stream, each optional.
//!
//! [`open`] reads tag headers and codec configuration to index packets in file order. Script
//! data, video command tags, and AVC end-of-sequence markers do not produce packets. Packet
//! payloads are read on demand with [`FlvFile::read_packet`]. Each stream requires an initial
//! sequence header, and repeated sequence headers must contain the same configuration. At least
//! one stream is required. The scan is bounded to 4,194,304 tags.
//!
//! Timestamps are the signed millisecond values carried by FLV. The caller's codec can derive
//! dimensions, sample rate, and channel count from the configuration record.

#![warn(missing_docs)]

use std::{fmt, io};

use crate::{ByteSource, CodecId, CodecParams};

const HEADER_SIZE: u64 = 9;
const TAG_HEADER_SIZE: u32 = 11;
const BACK_POINTER_SIZE: u64 = 4;
// Bound both the packet index and the work spent scanning files filled with skipped tags.
const MAX_TAGS: usize = 1 << 22;

/// Errors from reading an FLV file.
#[derive(Debug)]
#[non_exhaustive]
pub enum Error {
    /// The FLV signature is absent.
    NotFlv,
    /// A read failed.
    Io(io::Error),
    /// A structure or field ends before all its bytes are present.
    Truncated(&'static str),
    /// Structurally invalid data.
    Invalid(&'static str),
    /// A feature outside the supported subset.
    Unsupported(&'static str),
    /// A stream uses an unsupported codec. The ID is scoped to its stream kind.
    UnsupportedCodec {
        /// Audio or video.
        kind: StreamKind,
        /// The FLV `SoundFormat` or `CodecID` value.
        id: u8,
    },
    /// The file exceeds a size or allocation limit.
    TooLarge(&'static str),
    /// The requested packet index was out of range.
    NoSuchPacket(usize),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFlv => f.write_str("not an FLV file"),
            Self::Io(e) => write!(f, "FLV I/O error: {e}"),
            Self::Truncated(what) => write!(f, "truncated FLV {what}"),
            Self::Invalid(what) => write!(f, "invalid FLV: {what}"),
            Self::Unsupported(what) => write!(f, "unsupported FLV feature: {what}"),
            Self::UnsupportedCodec { kind, id } => {
                let (kind_name, codec) = match (kind, id) {
                    (StreamKind::Video, 2) => ("video", "Sorenson H.263"),
                    (StreamKind::Video, 3) => ("video", "Screen Video"),
                    (StreamKind::Video, 4) => ("video", "On2 VP6"),
                    (StreamKind::Video, 5) => ("video", "On2 VP6 with alpha"),
                    (StreamKind::Video, 6) => ("video", "Screen Video 2"),
                    (StreamKind::Video, _) => ("video", "unknown"),
                    (StreamKind::Audio, 2 | 14) => ("audio", "MP3"),
                    (StreamKind::Audio, _) => ("audio", "unknown"),
                };
                write!(f, "unsupported FLV {kind_name} codec: {codec} (ID {id})")
            }
            Self::TooLarge(what) => write!(f, "FLV size limit exceeded: {what}"),
            Self::NoSuchPacket(index) => write!(f, "FLV packet index {index} out of range"),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(e) => Some(e),
            _ => None,
        }
    }
}

/// Result type for reading FLV.
pub type Result<T> = std::result::Result<T, Error>;

/// The media carried by an FLV stream.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StreamKind {
    /// Video.
    Video,
    /// Audio.
    Audio,
}

/// A configured FLV stream.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stream {
    /// The stream's media kind.
    pub kind: StreamKind,
    params: CodecParams,
}

impl Stream {
    /// Decoder configuration. The extradata is the AVC decoder configuration record (`avcC`)
    /// for video or `AudioSpecificConfig` for audio, as carried in the sequence header.
    pub fn codec_params(&self) -> &CodecParams {
        &self.params
    }
}

/// An indexed FLV packet. Its codec payload is read separately.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Packet {
    /// Index into [`FlvFile::streams`].
    pub stream_index: usize,
    /// Decoding timestamp, in milliseconds.
    pub dts_ms: i64,
    /// Presentation timestamp, in milliseconds. For AVC this is DTS plus the signed composition offset.
    pub pts_ms: i64,
    /// Whether this is a video key frame. True for all AAC packets.
    pub keyframe: bool,
    payload: Payload,
}

impl Packet {
    /// Payload length in bytes, excluding the FLV tag headers.
    pub fn size(&self) -> u32 {
        self.payload.size
    }
}

/// Indexed FLV streams and packets, with media payloads left in the source.
#[derive(Debug)]
pub struct FlvFile {
    streams: Vec<Stream>,
    packets: Vec<Packet>,
}

impl FlvFile {
    /// Streams in order of their first sequence header.
    pub fn streams(&self) -> &[Stream] {
        &self.streams
    }

    /// Media packets in file order.
    pub fn packets(&self) -> &[Packet] {
        &self.packets
    }

    /// Read the indexed packet's codec payload from the same source passed to [`open`]. Video
    /// contains length-prefixed NAL units. Audio contains a raw AAC frame.
    pub fn read_packet(&self, src: &(impl ByteSource + ?Sized), index: usize) -> Result<Vec<u8>> {
        let packet = self.packets.get(index).ok_or(Error::NoSuchPacket(index))?;
        checked_end(packet.payload.offset, u64::from(packet.size()), src.len(), "packet payload")?;
        packet.payload.read(src, "packet payload")
    }

    fn index(&mut self, src: &(impl ByteSource + ?Sized), tag: MediaTag) -> Result<()> {
        let stream_index = self.streams.iter().position(|s| s.kind == tag.kind);
        match tag.data {
            MediaData::Config => {
                if let Some(stream) = stream_index.and_then(|i| self.streams.get(i)) {
                    if stream.params.extradata.len() as u64 != u64::from(tag.payload.size)
                        || stream.params.extradata != tag.payload.read(src, "codec configuration")?
                    {
                        return Err(Error::Unsupported("mid-stream codec configuration change"));
                    }
                } else {
                    let config = tag.payload.read(src, "codec configuration")?;
                    let codec = match tag.kind {
                        StreamKind::Audio => CodecId::Aac,
                        StreamKind::Video => CodecId::H264,
                    };
                    self.streams.push(Stream { kind: tag.kind, params: CodecParams::new(codec).with_extradata(config) });
                }
            }
            MediaData::Packet { dts_ms, pts_ms, keyframe } => {
                let stream_index = stream_index.ok_or(Error::Invalid("media packet before its codec configuration"))?;
                self.packets.try_reserve(1).map_err(|_| Error::TooLarge("packet index"))?;
                self.packets.push(Packet { stream_index, dts_ms, pts_ms, keyframe, payload: tag.payload });
            }
        }
        Ok(())
    }
}

/// Open and index a classic FLV file. If both streams use unsupported codecs, the error identifies
/// the video codec.
pub fn open(src: &(impl ByteSource + ?Sized)) -> Result<FlvFile> {
    let len = src.len();
    if read_array(src, 0, "file signature")? != *b"FLV" {
        return Err(Error::NotFlv);
    }
    let [version, flags, a, b, c, d] = read_array(src, 3, "file header")?;
    if version != 1 {
        return Err(Error::Unsupported("file version"));
    }
    if flags & !0b0000_0101 != 0 {
        return Err(Error::Invalid("reserved header flags are set"));
    }
    let data_offset = u64::from(u32::from_be_bytes([a, b, c, d]));
    if data_offset < HEADER_SIZE {
        return Err(Error::Invalid("data offset overlaps the file header"));
    }
    let mut offset = checked_end(data_offset, BACK_POINTER_SIZE, len, "initial previous-tag size")?;
    check_previous_tag_size(src, data_offset, 0)?;

    let mut file = FlvFile { streams: Vec::new(), packets: Vec::new() };
    let mut unsupported_audio = None;
    for _ in 0..MAX_TAGS {
        if offset == len {
            break;
        }
        let tag = Tag::read(src, offset, len)?;
        offset = tag.next_offset;
        let media = match tag.kind {
            8 if unsupported_audio.is_some() => None,
            8 => match tag.audio(src) {
                Err(error @ Error::UnsupportedCodec { .. }) => {
                    if file.streams.iter().any(|s| s.kind == StreamKind::Video) {
                        return Err(error);
                    }
                    // An unsupported audio tag may precede the first video tag.
                    unsupported_audio = Some(error);
                    None
                }
                result => Some(result?),
            },
            9 => tag.video(src)?,
            18 => None, // script data
            _ => return Err(Error::Unsupported("tag type")),
        };
        if let Some(media) = media {
            if let Some(error) = unsupported_audio {
                return Err(error);
            }
            file.index(src, media)?;
        }
    }
    if offset != len {
        return Err(Error::TooLarge("tag count"));
    }
    if let Some(error) = unsupported_audio {
        return Err(error);
    }
    if file.streams.is_empty() {
        return Err(Error::Invalid("no audio or video streams"));
    }
    Ok(file)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Payload {
    offset: u64,
    size: u32,
}

impl Payload {
    fn after(self, header_size: u32) -> Result<Self> {
        let size = self.size.checked_sub(header_size).ok_or(Error::Truncated("media tag header"))?;
        // The full payload extent was checked before reading the media tag header.
        Ok(Self { offset: self.offset + u64::from(header_size), size })
    }

    fn read(self, src: &(impl ByteSource + ?Sized), what: &'static str) -> Result<Vec<u8>> {
        let size = usize::try_from(self.size).map_err(|_| Error::TooLarge(what))?;
        let mut buf = Vec::new();
        buf.try_reserve_exact(size).map_err(|_| Error::TooLarge(what))?;
        buf.resize(size, 0);
        read_at(src, self.offset, &mut buf, what)?;
        Ok(buf)
    }
}

struct MediaTag {
    kind: StreamKind,
    payload: Payload,
    data: MediaData,
}

enum MediaData {
    Config,
    Packet { dts_ms: i64, pts_ms: i64, keyframe: bool },
}

struct Tag {
    kind: u8,
    timestamp_ms: i64,
    payload: Payload,
    next_offset: u64,
}

impl Tag {
    fn read(src: &(impl ByteSource + ?Sized), offset: u64, len: u64) -> Result<Self> {
        let payload_offset = checked_end(offset, u64::from(TAG_HEADER_SIZE), len, "tag header")?;
        let [flags, size_hi, size_mid, size_lo, ts_hi, ts_mid, ts_lo, ts_ext, id_hi, id_mid, id_lo] = read_array(src, offset, "tag header")?;
        let size = u32::from_be_bytes([0, size_hi, size_mid, size_lo]);
        let payload_end = checked_end(payload_offset, u64::from(size), len, "tag payload")?;
        let next_offset = checked_end(payload_end, BACK_POINTER_SIZE, len, "previous-tag size")?;
        check_previous_tag_size(src, payload_end, TAG_HEADER_SIZE + size)?;
        if [id_hi, id_mid, id_lo] != [0; 3] {
            return Err(Error::Invalid("nonzero tag stream ID"));
        }
        if flags & 0x20 != 0 {
            return Err(Error::Unsupported("filtered tags"));
        }
        if flags & 0xc0 != 0 {
            return Err(Error::Invalid("reserved tag flags are set"));
        }
        let timestamp_ms = i64::from(i32::from_be_bytes([ts_ext, ts_hi, ts_mid, ts_lo]));
        Ok(Self { kind: flags & 0x1f, timestamp_ms, payload: Payload { offset: payload_offset, size }, next_offset })
    }

    fn audio(&self, src: &(impl ByteSource + ?Sized)) -> Result<MediaTag> {
        let kind = StreamKind::Audio;
        let packet_type_offset = self.payload.after(1)?.offset;
        let [header] = read_array(src, self.payload.offset, "audio tag header")?;
        let codec = header >> 4;
        if codec != 10 {
            return Err(Error::UnsupportedCodec { kind, id: codec });
        }
        let payload = self.payload.after(2)?;
        let [packet_type] = read_array(src, packet_type_offset, "AAC packet type")?;
        let data = match packet_type {
            0 if payload.size >= 2 => MediaData::Config,
            0 => return Err(Error::Truncated("AudioSpecificConfig")),
            1 if payload.size > 0 => MediaData::Packet { dts_ms: self.timestamp_ms, pts_ms: self.timestamp_ms, keyframe: true },
            1 => return Err(Error::Invalid("empty AAC frame")),
            _ => return Err(Error::Unsupported("AAC packet type")),
        };
        Ok(MediaTag { kind, payload, data })
    }

    fn video(&self, src: &(impl ByteSource + ?Sized)) -> Result<Option<MediaTag>> {
        let kind = StreamKind::Video;
        let packet_type_offset = self.payload.after(1)?.offset;
        let [header] = read_array(src, self.payload.offset, "video tag header")?;
        let frame_type = header >> 4;
        let codec = header & 0x0f;
        if frame_type == 5 {
            // The command byte follows the whole video tag header, including AVC fields.
            self.payload.after(if codec == 7 { 6 } else { 2 })?;
            return Ok(None);
        }
        if !matches!(frame_type, 1..=4) {
            return Err(Error::Unsupported("video frame type"));
        }
        if codec != 7 {
            return Err(Error::UnsupportedCodec { kind, id: codec });
        }
        if frame_type == 3 {
            return Err(Error::Invalid("disposable AVC inter frame"));
        }
        let payload = self.payload.after(5)?;
        let [packet_type, a, b, c] = read_array(src, packet_type_offset, "AVC packet header")?;
        let data = match packet_type {
            0 if payload.size >= 7 => MediaData::Config,
            0 => return Err(Error::Truncated("AVC decoder configuration record")),
            1 if payload.size > 0 => {
                let sign = if a & 0x80 == 0 { 0 } else { 0xff };
                let composition_ms = i64::from(i32::from_be_bytes([sign, a, b, c]));
                MediaData::Packet { dts_ms: self.timestamp_ms, pts_ms: self.timestamp_ms + composition_ms, keyframe: matches!(frame_type, 1 | 4) }
            }
            1 => return Err(Error::Invalid("empty AVC access unit")),
            2 => return Ok(None), // end of sequence
            _ => return Err(Error::Unsupported("AVC packet type")),
        };
        Ok(Some(MediaTag { kind, payload, data }))
    }
}

fn read_at(src: &(impl ByteSource + ?Sized), offset: u64, buf: &mut [u8], what: &'static str) -> Result<()> {
    src.read_at(offset, buf).map_err(|e| if e.kind() == io::ErrorKind::UnexpectedEof { Error::Truncated(what) } else { Error::Io(e) })
}

fn read_array<const N: usize>(src: &(impl ByteSource + ?Sized), offset: u64, what: &'static str) -> Result<[u8; N]> {
    let mut buf = [0; N];
    read_at(src, offset, &mut buf, what)?;
    Ok(buf)
}

fn checked_end(offset: u64, size: u64, len: u64, what: &'static str) -> Result<u64> {
    offset.checked_add(size).filter(|&end| end <= len).ok_or(Error::Truncated(what))
}

fn check_previous_tag_size(src: &(impl ByteSource + ?Sized), offset: u64, expected: u32) -> Result<()> {
    if u32::from_be_bytes(read_array(src, offset, "previous-tag size")?) != expected {
        return Err(Error::Invalid("incorrect previous-tag size"));
    }
    Ok(())
}
