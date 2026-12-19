//! MPEG-1 and MPEG-2 video elementary streams (`.m2v`, `.m1v`, `.mpv`) played from a byte source.
//!
//! [`MpegEsSource::open`] indexes the coded frames once with
//! [`craft_media::mpegts::open_video_es`], which reads the file in bounded chunks; a coded frame's
//! bytes are read from the source only when it is decoded. What stays in memory is the index (a
//! few dozen bytes per coded frame), the decoder's reference pictures and a bounded cache of
//! decoded frames, not the file.
//!
//! - **Time.** Pictures are shown in display order, as the decoder outputs them: an I or P
//!   picture after the B pictures that follow it in the stream. An elementary stream has no
//!   timestamps, so the first picture shown is at zero and each coded frame (a frame picture or a
//!   pair of field pictures) lasts two fields at the sequence's frame rate. A frame picture with
//!   `repeat_first_field` lasts three fields; in a progressive sequence it lasts two frames, or
//!   three with `top_field_first` (ITU-T H.262 §6.3.10). A request gets the coded frame on screen
//!   at its time, so soft 3:2 pulldown shows each coded frame for two or three frame periods and
//!   the duration is the one a player shows. Fields are not recombined: each coded frame comes
//!   whole, its two fields woven, and the field order is not reported. B pictures that cannot be
//!   decoded because the previous GOP is missing (an open GOP at the start of a stream, or one
//!   whose `broken_link` says an edit removed it, H.262 §6.3.8) are not on the timeline.
//! - **Seeking.** A request decodes from the I picture its references go back to: for a B picture
//!   of an open GOP that is the I picture before its forward reference, in the previous GOP. B
//!   pictures that nothing predicts from are skipped on the way. Requests in display order carry
//!   on from the previous one without decoding again, and the most recent decoded frames are
//!   kept ([`CACHE_FRAMES`], [`CACHE_BYTES`]). A stream without regular I pictures seeks slowly.
//! - **Format.** Size, chroma format and frame rate come from the first sequence header (a
//!   reserved frame rate code reads as 25 fps). A seek to a GOP that does not repeat its
//!   sequence header configures the decoder with the last one before it. The pixel aspect ratio follows `aspect_ratio_information` and, in MPEG-2,
//!   the display size of the sequence display extension (H.262 §6.3.3, §6.3.6); MPEG-1 uses its
//!   pel aspect ratio table (ISO/IEC 11172-2 §2.4.3.2). Colour comes from the sequence display
//!   extension's colour description; without one, or for a code with no [`ColorInfo`] value, it
//!   follows the frame height as [`compositor_frame`] does (BT.601 below 720 lines, with 625-line
//!   primaries at 576 and 288 lines and 525-line ones otherwise; BT.709 from 720 lines). The range
//!   is limited: MPEG video has no full-range flag. A later sequence with another size decodes
//!   at that size, but the pictures around the change may be lost and are then errors.
//! - **Limits.** 4:4:4 is refused, as by the decoder, and so is a stream with more coded frames
//!   than [`craft_media::mpegts::open_video_es`] indexes, rather than shown in part; a coded
//!   frame above [`MAX_UNIT_BYTES`](craft_media::mpegts::MAX_UNIT_BYTES) is an error when it is
//!   read; the decoder refuses pictures above its memory budget.
//!
//! Written from ITU-T H.262 | ISO/IEC 13818-2 (02/2000) §6.2 and §6.3 and ISO/IEC 11172-2 (1993)
//! §2.4; the decoding is craft-video's.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, PoisonError};

use craft_audio::AudioBuffer;
use craft_color::ColorInfo;
use craft_frame::{Chroma, VideoFrame};
use craft_media::mpegts::{self, PictureInfo, Unit, VideoEs};
use craft_media::{CodecId, CodecParams};
use craft_time::{FrameRate, Tick};
use craft_video::TrackDecoder;
use craft_video::frame::ColorTags;
use craft_video::mpeg2::{ChromaFormat, SequenceInfo, probe, start_codes};

use crate::decoded::color_info;
use crate::{
    FrameRequest, HEAD_LEN, MediaError, MediaInfo, MediaKind, MediaSource, Result, SharedBytes, SharedSource, VideoStreamInfo, compositor_frame,
    read_range,
};

pub use craft_media::mpegts::sniff_video_es as sniff;

/// Most decoded frames a source keeps.
pub const CACHE_FRAMES: usize = 24;

/// Most bytes of decoded frames a source keeps (the newest frame is kept whatever its size).
pub const CACHE_BYTES: usize = 128 << 20;

/// A coded frame the decoder never outputs on the timeline.
const NOT_SHOWN: u32 = u32::MAX;

/// A [`ReaderOpener`](crate::ReaderOpener) for MPEG-1 and MPEG-2 video elementary streams: `None`
/// unless `head` starts with a sequence header ([`sniff`]).
pub fn reader_opener(name: &str, head: &[u8], reader: &SharedBytes) -> Option<Result<SharedSource>> {
    sniff(head).then(|| MpegEsSource::open(name, reader.clone()).map(|source| Arc::new(source) as SharedSource))
}

/// A picture on the timeline, in display order.
#[derive(Clone, Copy)]
struct Shown {
    /// Its coded frame.
    unit: u32,
    /// The first field it is shown for, counted in fields from the start.
    field: u32,
}

/// What a request needs to know about a coded frame (in stream order).
#[derive(Clone, Copy)]
struct Coded {
    /// Its index on the timeline, or [`NOT_SHOWN`].
    shown: u32,
    /// The coded frame to start decoding from for this one to come out.
    from: u32,
    /// The coded frame whose decoding outputs this one: the next I or P picture for an I or P
    /// picture (the number of coded frames when only the end of the stream does), itself for a B
    /// picture.
    out: u32,
    /// A B picture without sequence or GOP headers: nothing predicts from it.
    skippable: bool,
    /// The coded frame that carries the sequence header in effect here: this one, or the last
    /// one before it that has one.
    sequence: u32,
}

/// The displayed pictures and the decoding plan of each coded frame.
struct Timeline {
    shown: Vec<Shown>,
    coded: Vec<Coded>,
    fields: u32,
}

/// Fields a coded frame is shown for (H.262 §6.3.10).
fn fields_shown(p: &PictureInfo, progressive_sequence: bool) -> u32 {
    match (p.structure, p.repeat_first_field, progressive_sequence, p.top_field_first) {
        (3, true, false, _) => 3,
        (3, true, true, false) => 4,
        (3, true, true, true) => 6,
        _ => 2,
    }
}

/// Lays the coded frames out in display order the way the decoder outputs them: it holds each I
/// or P picture until the next one (or the end) and outputs a B picture at once, but only when
/// it has both references, or the newest one in a closed GOP. The B pictures that a GOP's
/// `broken_link` marks (those right after its first I picture, in an open GOP: H.262 §6.3.8) are
/// left out, although the decoder outputs them with the missing reference concealed.
fn timeline(units: &[Unit], progressive_sequence: bool) -> Timeline {
    let index = |i: usize| u32::try_from(i).unwrap_or(u32::MAX);
    let mut coded: Vec<Coded> = Vec::with_capacity(units.len());
    let mut order = Vec::with_capacity(units.len());
    let mut held: Option<usize> = None;
    let mut anchors = 0u8;
    let mut closed = false;
    // the B pictures from here to the next reference picture lost their forward reference
    let mut broken = false;
    // the coded frame that carried the current GOP header, and the last I picture at or before
    // the newest and the older reference
    let mut gop_at = 0;
    let mut sequence_at = 0;
    let mut last_key = 0;
    let (mut key_newer, mut key_older) = (0, 0);
    for (i, u) in units.iter().enumerate() {
        let mut c = Coded { shown: NOT_SHOWN, from: index(i), out: index(i), skippable: false, sequence: 0 };
        if let Some(p) = u.picture {
            if p.sequence_header {
                sequence_at = i;
            }
            c.sequence = index(sequence_at);
            if p.gop {
                closed = p.closed_gop;
                broken = p.broken_link && !p.closed_gop;
                gop_at = i;
            }
            match p.coding_type {
                // I, P and (MPEG-1) D pictures are references
                1 | 2 | 4 => {
                    // the GOP's first I picture starts the broken B pictures, the next reference ends them
                    broken &= p.gop;
                    if p.coding_type != 2 {
                        last_key = i;
                    }
                    if let Some(h) = held.replace(i)
                        && let Some(prev) = coded.get_mut(h)
                    {
                        prev.out = index(i);
                        order.push(h);
                    }
                    key_older = key_newer;
                    key_newer = last_key;
                    c.from = index(key_newer);
                    anchors = anchors.saturating_add(1).min(2);
                }
                3 => {
                    c.skippable = !p.sequence_header && !p.gop;
                    if !broken && (anchors == 2 || (anchors == 1 && closed)) {
                        // a closed GOP's B pictures predict from its own pictures only
                        c.from = index(if closed { gop_at.min(key_newer) } else { key_older });
                        order.push(i);
                    }
                }
                _ => {}
            }
        }
        coded.push(c);
    }
    if let Some(h) = held
        && let Some(last) = coded.get_mut(h)
    {
        last.out = index(units.len());
        order.push(h);
    }
    let mut shown = Vec::with_capacity(order.len());
    let mut fields = 0u32;
    for u in order {
        if let Some(c) = coded.get_mut(u) {
            c.shown = index(shown.len());
        }
        shown.push(Shown { unit: index(u), field: fields });
        let n = units.get(u).and_then(|u| u.picture).map_or(2, |p| fields_shown(&p, progressive_sequence));
        fields = fields.saturating_add(n);
    }
    Timeline { shown, coded, fields }
}

/// The sequence header and its extensions at the start of the file: the configuration that lets
/// the decoder start at a GOP without one.
fn sequence_config(head: &[u8]) -> Vec<u8> {
    let codes = start_codes(head);
    let Some(first) = codes.iter().position(|&(_, code)| code == 0xB3) else { return Vec::new() };
    let start = codes[first].0;
    // the extensions and user data that follow it; it ends at a GOP or picture header
    let end = codes[first + 1..].iter().find(|&&(_, code)| code != 0xB5 && code != 0xB2).map_or(head.len(), |&(pos, _)| pos);
    head.get(start..end).map(<[u8]>::to_vec).unwrap_or_default()
}

/// Decoded frames by timeline index, least recently used first.
#[derive(Default)]
struct Cache {
    frames: VecDeque<(usize, Arc<VideoFrame>)>,
    bytes: usize,
}

impl Cache {
    fn get(&mut self, shown: usize) -> Option<Arc<VideoFrame>> {
        let at = self.frames.iter().position(|(s, _)| *s == shown)?;
        let entry = self.frames.remove(at)?;
        let frame = entry.1.clone();
        self.frames.push_back(entry);
        Some(frame)
    }

    fn insert(&mut self, shown: usize, frame: Arc<VideoFrame>) {
        if let Some(at) = self.frames.iter().position(|(s, _)| *s == shown)
            && let Some((_, old)) = self.frames.remove(at)
        {
            self.bytes = self.bytes.saturating_sub(old.byte_size());
        }
        self.bytes = self.bytes.saturating_add(frame.byte_size());
        self.frames.push_back((shown, frame));
        while self.frames.len() > CACHE_FRAMES || (self.bytes > CACHE_BYTES && self.frames.len() > 1) {
            let Some((_, old)) = self.frames.pop_front() else { break };
            self.bytes = self.bytes.saturating_sub(old.byte_size());
        }
    }
}

/// The decoder and where it is in the stream.
#[derive(Default)]
struct State {
    /// `None` before the first request and after a read error.
    decoder: Option<TrackDecoder>,
    /// The coded frame decoding started from.
    started: usize,
    /// The next coded frame to give the decoder.
    next: usize,
    /// The decoder has been flushed at the end of the stream.
    flushed: bool,
    cache: Cache,
}

/// An MPEG-1 or MPEG-2 video elementary stream whose coded frames are read from the source when
/// they are decoded.
pub struct MpegEsSource {
    source: SharedBytes,
    es: VideoEs,
    info: MediaInfo,
    /// Two fields per frame of the sequence's frame rate.
    field_rate: FrameRate,
    shown: Vec<Shown>,
    coded: Vec<Coded>,
    /// The decoder configuration from the first sequence header.
    params: CodecParams,
    state: Mutex<State>,
}

fn es_error(name: &str, e: mpegts::Error) -> MediaError {
    match e {
        mpegts::Error::NotMpeg => MediaError::Unsupported(format!("{name}: not an MPEG video elementary stream")),
        mpegts::Error::Io(e) => MediaError::Io(format!("{name}: {e}")),
        e => MediaError::Decode(format!("{name}: {e}")),
    }
}

fn chroma(c: ChromaFormat) -> Chroma {
    match c {
        ChromaFormat::Yuv420 => Chroma::C420,
        ChromaFormat::Yuv422 => Chroma::C422,
        ChromaFormat::Yuv444 => Chroma::C444,
    }
}

/// Bits per second of `bytes` shown over `fields` fields at `field_rate`.
fn average_bitrate(bytes: u64, fields: u32, field_rate: FrameRate) -> Option<u64> {
    let den = u128::from(fields).checked_mul(u128::try_from(field_rate.den).ok()?)?;
    let bits = u128::from(bytes).checked_mul(8)?.checked_mul(u128::try_from(field_rate.num).ok()?)?;
    bits.checked_div(den).and_then(|b| u64::try_from(b).ok())
}

impl MpegEsSource {
    /// Index the coded frames of the elementary stream in `source` without loading it. A file
    /// that does not start with a sequence header is [`MediaError::Unsupported`], and so is a
    /// sequence the decoder does not take (4:4:4, or a picture size beyond its limit) and a
    /// stream with more coded frames than the index holds.
    pub fn open(name: &str, source: SharedBytes) -> Result<Self> {
        let len = source.len();
        let head = read_range(&*source, 0, HEAD_LEN).map_err(|e| MediaError::Io(format!("{name}: {e}")))?;
        if !sniff(&head) {
            return Err(es_error(name, mpegts::Error::NotMpeg));
        }
        let seq: SequenceInfo =
            probe(&head).ok_or_else(|| MediaError::Unsupported(format!("{name}: the MPEG video sequence header is damaged or not supported")))?;
        if seq.chroma == ChromaFormat::Yuv444 {
            return Err(MediaError::Unsupported(format!("{name}: MPEG video 4:4:4")));
        }
        let es = mpegts::open_video_es(&*source).map_err(|e| es_error(name, e))?;
        // A scan warning (today only that the index stopped early) means part of the stream
        // would be missing from a timeline that looks whole.
        if let Some(warning) = es.warnings.first() {
            return Err(MediaError::Unsupported(format!("{name}: {warning}")));
        }
        let Timeline { shown, coded, fields } = timeline(&es.units, seq.progressive_sequence);
        if shown.is_empty() {
            return Err(MediaError::Decode(format!("{name}: no MPEG video picture to show")));
        }
        let rate = seq.frame_rate.filter(|&(n, d)| n > 0 && d > 0).map_or(FrameRate::FPS_25, |(n, d)| FrameRate::new(i64::from(n), i64::from(d)));
        let field_rate = FrameRate::new(rate.num.saturating_mul(2), rate.den);
        let tags =
            seq.colour.map_or(ColorTags::UNSPECIFIED, |(primaries, transfer, matrix)| ColorTags { primaries, transfer, matrix, full_range: false });
        let color: ColorInfo = color_info(tags, seq.height);
        let par = if seq.sar.0 > 0 && seq.sar.1 > 0 { seq.sar } else { (1, 1) };
        let info = MediaInfo {
            name: name.into(),
            kind: MediaKind::Movie,
            duration: field_rate.tick_of(i64::from(fields)),
            video: Some(VideoStreamInfo {
                width: seq.width,
                height: seq.height,
                frame_rate: rate,
                par,
                codec: seq.codec_name(),
                pixel_format: format!("YUV {} 8-bit", chroma(seq.chroma).label()),
                color,
                has_alpha: false,
                bitrate: average_bitrate(len, fields, field_rate),
                hdr: None,
                dolby_vision: None,
            }),
            audio_streams: Vec::new(),
            container: "MPEG video elementary stream".into(),
            start_timecode: None,
            file_size: Some(len),
        };
        let params = CodecParams::new(CodecId::Mpeg2Video).with_extradata(sequence_config(&head));
        Ok(Self { source, es, info, field_rate, shown, coded, params, state: Mutex::new(State::default()) })
    }

    /// The decoder configuration for decoding from coded frame `from`: the sequence header in
    /// effect there, read from the coded frame that carries it when that is neither the first one
    /// (the configuration at hand) nor `from` itself (which applies its own).
    fn params_at(&self, from: usize) -> Result<CodecParams> {
        let sequence = self.coded.get(from).map_or(0, |c| c.sequence as usize);
        if sequence == 0 || sequence == from {
            return Ok(self.params.clone());
        }
        let bytes = self.es.read_unit(&*self.source, sequence).map_err(|e| es_error("MPEG video", e))?;
        Ok(CodecParams::new(CodecId::Mpeg2Video).with_extradata(sequence_config(&bytes)))
    }

    /// The timeline index on screen at `time`.
    fn shown_at(&self, time: Tick) -> usize {
        let field = u32::try_from(self.field_rate.frame_at(time.max(Tick::ZERO))).unwrap_or(u32::MAX);
        self.shown.partition_point(|s| s.field <= field).saturating_sub(1)
    }

    /// Decoded frame `target` of the timeline.
    fn picture(&self, target: usize) -> Result<Arc<VideoFrame>> {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(frame) = state.cache.get(target) {
            return Ok(frame);
        }
        let shown = self.shown.get(target).ok_or_else(|| MediaError::Decode("MPEG video: picture out of range".into()))?;
        let unit = shown.unit as usize;
        let plan = self.coded.get(unit).copied().ok_or_else(|| MediaError::Decode("MPEG video: coded frame out of range".into()))?;
        let (from, out) = (plan.from as usize, plan.out as usize);
        let units = self.es.units.len();
        let carry_on = state.decoder.is_some() && !state.flushed && state.started <= from && from <= state.next && state.next <= out;
        if !carry_on {
            // a new decoder, configured with the sequence header in effect where decoding starts,
            // rather than a reset one: a reset decoder keeps the last sequence it saw
            let params = self.params_at(from)?;
            state.decoder = Some(TrackDecoder::new(&params).map_err(|e| MediaError::Decode(format!("MPEG video: {e}")))?);
            state.started = from;
            state.next = from;
            state.flushed = false;
        }
        let mut found = None;
        while found.is_none() && !(out < units && state.next > out) {
            let pictures = if state.next < units {
                let i = state.next;
                state.next += 1;
                if i != unit && self.coded.get(i).is_some_and(|c| c.skippable) {
                    continue;
                }
                let bytes = match self.es.read_unit(&*self.source, i) {
                    Ok(bytes) => bytes,
                    Err(e) => {
                        // the decoder missed this frame: the next request starts again
                        state.decoder = None;
                        return Err(es_error("MPEG video", e));
                    }
                };
                let Some(decoder) = state.decoder.as_mut() else { break };
                // a damaged picture is concealed or dropped; decoding goes on with the next one
                decoder.decode(&bytes, i64::try_from(i).unwrap_or(i64::MAX)).unwrap_or_default()
            } else if !state.flushed {
                state.flushed = true;
                state.decoder.as_mut().map(|d| d.flush().unwrap_or_default()).unwrap_or_default()
            } else {
                break;
            };
            for picture in pictures {
                let Some(on) = picture.pts.and_then(|p| usize::try_from(p).ok()).and_then(|u| self.coded.get(u)).map(|c| c.shown as usize) else {
                    continue;
                };
                let Some(at) = self.shown.get(on) else { continue };
                let pts = self.field_rate.tick_of(i64::from(at.field));
                match compositor_frame(picture, pts) {
                    Ok(frame) => {
                        let frame = Arc::new(frame);
                        if on == target {
                            found = Some(frame.clone());
                        }
                        state.cache.insert(on, frame);
                    }
                    Err(e) if on == target => return Err(e),
                    Err(_) => {}
                }
            }
        }
        found.ok_or_else(|| MediaError::Decode(format!("MPEG video: picture {target} could not be decoded")))
    }
}

impl MediaSource for MpegEsSource {
    fn info(&self) -> &MediaInfo {
        &self.info
    }

    fn video_frame(&self, req: FrameRequest) -> Result<Arc<VideoFrame>> {
        self.picture(self.shown_at(req.time))
    }

    fn audio(&self, _start: i64, _frames: usize, _sample_rate: u32) -> Result<AudioBuffer> {
        Err(MediaError::NoStream("audio"))
    }
}
