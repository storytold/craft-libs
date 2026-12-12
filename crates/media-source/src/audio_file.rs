//! Standalone audio files, read and decoded a block at a time.
//!
//! [`AudioFileSource`] plays a WAV, AIFF, FLAC, MPEG audio (MP1, MP2, MP3), raw AAC (ADTS),
//! AC-3 / E-AC-3, Ogg (Opus, Vorbis, FLAC) or CAF file through [`craft_audio::Decoder`], which
//! reads the file packet by packet and seeks to the sample. The source holds the caller's
//! [`SharedBytes`], not a copy of the file, and decodes only what a read asks for; a decoder keeps
//! at most one decoded block and a few thousand frames before its position. So memory does not grow
//! with the file's length, except for the packet index that craft-audio keeps for Ogg files and raw
//! streams (tens of bytes per packet; opening them reads through the file once to build it).
//!
//! The formats craft-audio decodes through symphonia (its `decode` feature) are the exception:
//! FLAC, Vorbis, CAF, ADPCM, A-law and µ-law, and free-format MP3, which its README lists. A decoder
//! for one of those reads the whole file into memory when it opens, so the source keeps a single
//! decoder, and one copy of the file, for a file its first decoder read whole. Their decoded audio
//! is still not kept. Without craft-audio's `decode` feature they are not opened here.
//!
//! A file whose headers give no length (an MP3 without a Xing frame) is decoded once when it is
//! opened, to count its frames, keeping none of them.
//!
//! [`MediaSource::audio`] returns exactly the frames asked for: silence before the file's start and
//! after its end. A read that continues where a decoder stopped goes on decoding; any other read
//! seeks. Up to three decoders stay open (one for a file read whole), each at its own position, so
//! readers that take turns (a player and a waveform overview of the same file) each continue
//! without seeking: a read takes the decoder that reaches its start with the least decoding, opens
//! another while fewer than three are open, and otherwise moves the one used least recently. A read
//! while all of them are in use waits for one.
//!
//! A read at another sample rate places output frame `k` at file position `k × file rate / rate`
//! (exactly, in integers) and interpolates linearly between the two file frames around it, so frame
//! `k` depends on nothing but `k`: the output is the same however a span is split into reads, and
//! has no delay. There is no anti-aliasing filter when the rate goes down.
//!
//! [`reader_opener`] is a [`crate::ReaderOpener`] for these files. Their first bytes decide: MP4,
//! QuickTime and Matroska files, and Ogg files with a video stream, are left to the openers of
//! those containers, which see their other tracks too.
//!
//! Not built for single-threaded WebAssembly, where craft-audio's decoder is not `Send`.

use std::io;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};

use craft_audio::{AudioBuffer, AudioError, AudioInfo, Container, DecodeOptions, Decoder, SampleFormat};
use craft_frame::VideoFrame;
use craft_media::ByteSource;
use craft_time::Tick;

use crate::{
    AudioStreamInfo, DEFAULT_MAX_MEDIA_BYTES, FrameRequest, HEAD_LEN, MediaError, MediaInfo, MediaKind, MediaSource, Result, SharedBytes,
    SharedSource, allocate,
};

/// Decoders one source keeps open, each at its own position.
const MAX_DECODERS: usize = 3;
/// Decoded frames a decoder keeps before the end of its last read, so that a read starting a little
/// earlier (a rate conversion's next read starts at the frame before) needs no seek; fewer when the
/// file has more than 16 channels.
const KEEP_BEHIND: u64 = 4096;
/// Most samples (frames × channels) a decoder keeps before the end of its last read.
const MAX_KEEP_SAMPLES: usize = 1 << 16;
/// A read that starts at most this many frames past a decoder's position decodes up to it instead of
/// seeking.
const SKIP_AHEAD: u64 = 1 << 14;
/// Most samples (frames × channels) of the file's audio that a rate conversion reads in one step.
const MAX_SPAN_SAMPLES: usize = 1 << 20;

/// A standalone audio file, decoded block by block when it is read.
pub struct AudioFileSource {
    info: MediaInfo,
    bytes: SharedBytes,
    /// The name's extension, for craft-audio when the bytes do not say what the file is.
    hint: Option<String>,
    rate: u32,
    channels: usize,
    /// Frames in the file.
    frames: u64,
    /// Decoders kept open at most: one when a decoder holds the whole file.
    decoders: usize,
    pool: Mutex<Pool>,
    /// Signalled when a decoder is returned or a place for one is freed.
    freed: Condvar,
}

/// The decoders not in use, and how many are.
struct Pool {
    idle: Vec<Cursor>,
    lent: usize,
    /// Counts reads, for least-recently-used choice.
    clock: u64,
}

/// A decoder and the decoded frames it holds: `start .. start + held[c].len()`, one `Vec` per
/// channel.
struct Cursor {
    dec: Decoder<'static>,
    held: Vec<Vec<f32>>,
    start: u64,
    /// The decoder has no audio after the held frames.
    ended: bool,
    /// The read that last used this decoder.
    used: u64,
    /// Frames kept before the end of the last read.
    keep: u64,
}

impl Cursor {
    fn new(dec: Decoder<'static>, channels: usize) -> Cursor {
        let keep = (MAX_KEEP_SAMPLES / channels.max(1)) as u64;
        Cursor { dec, held: vec![Vec::new(); channels], start: 0, ended: false, used: 0, keep: keep.clamp(2, KEEP_BEHIND) }
    }

    /// The frame after the held ones: where decoding goes on.
    fn end(&self) -> u64 {
        self.start.saturating_add(self.held.first().map_or(0, |c| c.len() as u64))
    }

    /// Frames to decode and drop before this decoder reaches `at` without seeking; `None` when it
    /// would seek.
    fn distance(&self, at: u64) -> Option<u64> {
        (self.start <= at && at <= self.end().saturating_add(SKIP_AHEAD)).then(|| at.saturating_sub(self.end()))
    }

    /// Forget the frames before `frame`.
    fn drop_before(&mut self, frame: u64) {
        let held = self.held.first().map_or(0, Vec::len);
        let n = usize::try_from(frame.saturating_sub(self.start)).unwrap_or(usize::MAX).min(held);
        for c in &mut self.held {
            c.drain(..n);
        }
        self.start = self.start.saturating_add(n as u64);
    }

    /// Decode the next block onto the held frames, or note the end of the audio.
    fn decode_next(&mut self) -> std::result::Result<(), AudioError> {
        match self.dec.next_block()? {
            Some(block) => self.push(block),
            None => {
                self.ended = true;
                Ok(())
            }
        }
    }

    /// Append a decoded block. A block with another channel count is silence of its length, as in
    /// `craft_audio::decode`, so that the audio after it keeps its place.
    fn push(&mut self, block: AudioBuffer) -> std::result::Result<(), AudioError> {
        let n = block.frames();
        let same = block.channels.len() == self.held.len();
        for (c, held) in self.held.iter_mut().enumerate() {
            held.try_reserve(n).map_err(|_| AudioError::TooLarge("cannot hold a decoded block".into()))?;
            match block.channels.get(c).filter(|_| same).and_then(|s| s.get(..n)) {
                Some(samples) => held.extend_from_slice(samples),
                None => held.resize(held.len() + n, 0.0),
            }
        }
        Ok(())
    }

    /// Hold or decode `at` next: decode up to it when it is a little ahead, else seek to it.
    fn reach(&mut self, at: u64) -> std::result::Result<(), AudioError> {
        if self.distance(at).is_none() {
            let resumed = self.dec.seek(at)?;
            for c in &mut self.held {
                c.clear();
            }
            self.start = resumed;
            self.ended = false;
        }
        while self.end() < at && !self.ended {
            self.drop_before(self.end());
            self.decode_next()?;
        }
        self.drop_before(at.saturating_sub(self.keep));
        Ok(())
    }

    /// Copy the file's frames `first .. end` into `out`, where index 0 is file frame `origin`.
    fn copy(&mut self, first: u64, end: u64, origin: i64, out: &mut [Vec<f32>]) -> std::result::Result<(), AudioError> {
        self.reach(first)?;
        let mut at = first;
        loop {
            let upto = self.end().min(end);
            if at < upto {
                let (Some(from), Some(to)) = (at.checked_sub(self.start), u64::try_from(i128::from(at) - i128::from(origin)).ok()) else {
                    return Err(AudioError::Malformed("decoder position lost".into()));
                };
                let (from, to, len) = (index(from), index(to), index(upto - at));
                for (o, h) in out.iter_mut().zip(&self.held) {
                    if let (Some(dst), Some(src)) = (o.get_mut(to..to.saturating_add(len)), h.get(from..from.saturating_add(len))) {
                        dst.copy_from_slice(src);
                    }
                }
                at = upto;
            }
            if at >= end || self.ended {
                break;
            }
            self.drop_before(at.saturating_sub(self.keep));
            self.decode_next()?;
        }
        self.drop_before(end.saturating_sub(self.keep));
        Ok(())
    }
}

fn index(n: u64) -> usize {
    usize::try_from(n).unwrap_or(usize::MAX)
}

/// A decoder taken from the pool for one read. Dropping it returns the decoder, or frees its place
/// when the read failed and its position is unknown.
struct Lease<'a> {
    source: &'a AudioFileSource,
    cursor: Option<Cursor>,
}

impl Drop for Lease<'_> {
    fn drop(&mut self) {
        let mut pool = lock(&self.source.pool);
        pool.lent = pool.lent.saturating_sub(1);
        if let Some(cursor) = self.cursor.take() {
            pool.idle.push(cursor);
        }
        drop(pool);
        self.source.freed.notify_one();
    }
}

fn lock(pool: &Mutex<Pool>) -> MutexGuard<'_, Pool> {
    pool.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The idle decoder for a read from `at`: the one that reaches it with the least decoding, else,
/// when no other may be opened, the least recently used.
fn pick(idle: &[Cursor], at: u64, may_open: bool) -> Option<usize> {
    let near = idle.iter().enumerate().filter_map(|(i, c)| Some((c.distance(at)?, i))).min().map(|(_, i)| i);
    near.or_else(|| if may_open { None } else { idle.iter().enumerate().min_by_key(|(_, c)| c.used).map(|(i, _)| i) })
}

/// The caller's bytes, noting the longest single read. craft-audio reads a file it decodes through
/// symphonia in one read of the whole file, and the decoder keeps that copy.
struct Watched {
    bytes: SharedBytes,
    longest: AtomicU64,
}

impl ByteSource for Watched {
    fn len(&self) -> u64 {
        self.bytes.len()
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<()> {
        self.longest.fetch_max(buf.len() as u64, Ordering::Relaxed);
        self.bytes.read_at(offset, buf)
    }
}

fn media_error(name: &str, e: AudioError) -> MediaError {
    match e {
        AudioError::Unsupported(m) | AudioError::TooLarge(m) => MediaError::Unsupported(format!("{name}: {m}")),
        AudioError::Io(e) => MediaError::Io(format!("{name}: {e}")),
        e => MediaError::Decode(format!("{name}: {e}")),
    }
}

impl AudioFileSource {
    /// Open the audio file read from `bytes`. `name` is the file's name; its extension tells
    /// craft-audio the format only when the bytes do not.
    pub fn open(name: &str, bytes: SharedBytes) -> Result<Self> {
        let hint = Path::new(name).extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase);
        let err = |e| media_error(name, e);
        let watched = Arc::new(Watched { bytes: bytes.clone(), longest: AtomicU64::new(0) });
        let mut dec = Decoder::open(watched.clone(), hint.as_deref(), &DecodeOptions::default()).map_err(err)?;
        // Every read of a file smaller than its head takes it whole: that copy is small.
        let size = bytes.len();
        let decoders = if size > HEAD_LEN as u64 && watched.longest.load(Ordering::Relaxed) >= size { 1 } else { MAX_DECODERS };
        let header = dec.info().clone();
        if header.sample_rate == 0 {
            return Err(MediaError::Unsupported(format!("{name}: no sample rate")));
        }
        // The first block's channel count is the file's, as for `craft_audio::decode`.
        let first = dec.next_block().map_err(err)?;
        let channels = first.as_ref().map_or(usize::from(header.channels), |b| b.channels.len());
        if channels == 0 {
            return Err(MediaError::Decode(format!("{name}: no audio channels")));
        }
        let mut cursor = Cursor::new(dec, channels);
        match first {
            Some(block) => cursor.push(block).map_err(err)?,
            None => cursor.ended = true,
        }
        let (frames, idle) = if cursor.dec.length_known() {
            (header.frames, vec![cursor])
        } else {
            // Counted by decoding to the end, keeping nothing. That decoder is spent: the first
            // read opens another.
            let mut frames = cursor.end();
            while !cursor.ended
                && let Some(block) = cursor.dec.next_block().map_err(err)?
            {
                frames = frames.saturating_add(block.frames() as u64);
            }
            (frames, Vec::new())
        };
        let info = media_info(name, &header, channels, frames, size);
        let pool = Mutex::new(Pool { idle, lent: 0, clock: 0 });
        Ok(Self { info, bytes, hint, rate: header.sample_rate, channels, frames, decoders, pool, freed: Condvar::new() })
    }

    /// A decoder for a read from `at`, waiting while all of them are in use.
    fn lease(&self, at: u64) -> Result<Lease<'_>> {
        let mut pool = lock(&self.pool);
        loop {
            pool.clock = pool.clock.wrapping_add(1);
            let used = pool.clock;
            let may_open = pool.idle.len().saturating_add(pool.lent) < self.decoders;
            if let Some(i) = pick(&pool.idle, at, may_open) {
                let mut cursor = pool.idle.swap_remove(i);
                cursor.used = used;
                pool.lent += 1;
                return Ok(Lease { source: self, cursor: Some(cursor) });
            }
            if may_open {
                pool.lent += 1;
                drop(pool);
                // Dropped on an error, the lease frees the place it took.
                let mut lease = Lease { source: self, cursor: None };
                let dec = Decoder::open(self.bytes.clone(), self.hint.as_deref(), &DecodeOptions::default())
                    .map_err(|e| media_error(&self.info.name, e))?;
                let mut cursor = Cursor::new(dec, self.channels);
                cursor.used = used;
                lease.cursor = Some(cursor);
                return Ok(lease);
            }
            pool = self.freed.wait(pool).unwrap_or_else(PoisonError::into_inner);
        }
    }

    /// Write the file's frames `from .. from + n` to `out[c][0 .. n]`; frames outside the file are
    /// left as they are.
    fn read_frames(&self, from: i64, n: usize, out: &mut [Vec<f32>]) -> Result<()> {
        let first = u64::try_from(from).unwrap_or(0).min(self.frames);
        let end = u64::try_from(from.saturating_add(i64::try_from(n).unwrap_or(i64::MAX))).unwrap_or(0).min(self.frames);
        if first >= end {
            return Ok(());
        }
        let mut lease = self.lease(first)?;
        let Some(cursor) = lease.cursor.as_mut() else {
            return Err(MediaError::Decode(format!("{}: no decoder", self.info.name)));
        };
        let copied = cursor.copy(first, end, from, out);
        if copied.is_err() {
            // The decoder's position is unknown after a failure: open a new one next time.
            lease.cursor = None;
        }
        copied.map_err(|e| media_error(&self.info.name, e))
    }

    /// Output frames `start .. start + n` at `rate` into `out`: frame `k` is read at file position
    /// `k × self.rate / rate`, between the two file frames around it (the last frame stands for the
    /// one after it).
    fn convert(&self, start: i64, n: usize, rate: u32, out: &mut [Vec<f32>]) -> Result<()> {
        let (from, to, total) = (i128::from(self.rate), i128::from(rate), i128::from(self.frames));
        // Output frames inside the file: 0 <= k × from < total × to.
        let first = i128::from(start).max(0);
        let end = (i128::from(start) + n as i128).min((total * to + from - 1) / from);
        let span = (MAX_SPAN_SAMPLES / self.channels).max(2) as i128;
        let mut k = first;
        while k < end {
            let i = k * from / to;
            // The last output frame whose two file frames are within `span` frames from `i`.
            let last = ((i + span - 1) * to - 1) / from;
            let stop = end.min(last + 1).max(k + 1);
            let len = ((stop - 1) * from / to + 2).min(total) - i;
            let len = usize::try_from(len).map_err(|_| MediaError::Decode("audio span out of range".into()))?;
            let mut src = self.silence(len)?;
            self.read_frames(i64::try_from(i).unwrap_or(i64::MAX), len, &mut src)?;
            for kk in k..stop {
                let p = kk * from;
                let (j, frac) = (index(u64::try_from(p / to - i).unwrap_or(u64::MAX)), ((p % to) as f64 / to as f64) as f32);
                let o = index(u64::try_from(kk - i128::from(start)).unwrap_or(u64::MAX));
                for (dst, s) in out.iter_mut().zip(&src) {
                    let a = s.get(j).copied().unwrap_or(0.0);
                    let b = s.get(j.saturating_add(1)).copied().unwrap_or(a);
                    if let Some(d) = dst.get_mut(o) {
                        *d = a + (b - a) * frac;
                    }
                }
            }
            k = stop;
        }
        Ok(())
    }

    /// `frames` frames of silence in the file's channels, within the media buffer limit.
    fn silence(&self, frames: usize) -> Result<Vec<Vec<f32>>> {
        if frames.checked_mul(self.channels).and_then(|n| n.checked_mul(std::mem::size_of::<f32>())).is_none_or(|b| b > DEFAULT_MAX_MEDIA_BYTES) {
            return Err(MediaError::Decode("audio request exceeds the media buffer limit".into()));
        }
        (0..self.channels).map(|_| allocate::<f32>(frames, DEFAULT_MAX_MEDIA_BYTES).map_err(MediaError::from)).collect()
    }
}

fn media_info(name: &str, header: &AudioInfo, channels: usize, frames: u64, size: u64) -> MediaInfo {
    let bits_per_sample = match header.sample_format {
        SampleFormat::Int8 => Some(8),
        SampleFormat::Int16 => Some(16),
        SampleFormat::Int24 => Some(24),
        SampleFormat::Int32 | SampleFormat::Float32 => Some(32),
        SampleFormat::Float64 => Some(64),
        _ => None,
    };
    MediaInfo {
        name: name.into(),
        kind: MediaKind::AudioOnly,
        duration: Tick::from_units(i64::try_from(frames).unwrap_or(i64::MAX), i64::from(header.sample_rate)),
        video: None,
        audio_streams: vec![AudioStreamInfo {
            sample_rate: header.sample_rate,
            channels: u32::try_from(channels).unwrap_or(u32::MAX),
            codec: header.codec.name().into(),
            bits_per_sample,
        }],
        container: header.container.name().into(),
        start_timecode: None,
        file_size: Some(size),
    }
}

impl MediaSource for AudioFileSource {
    fn info(&self) -> &MediaInfo {
        &self.info
    }

    fn video_frame(&self, _req: FrameRequest) -> Result<Arc<VideoFrame>> {
        Err(MediaError::NoStream("video"))
    }

    fn audio(&self, start: i64, frames: usize, sample_rate: u32) -> Result<AudioBuffer> {
        if sample_rate == 0 {
            return Err(MediaError::Decode("audio sample rate must be nonzero".into()));
        }
        let mut out = self.silence(frames)?;
        if sample_rate == self.rate {
            self.read_frames(start, frames, &mut out)?;
        } else {
            self.convert(start, frames, sample_rate, &mut out)?;
        }
        Ok(AudioBuffer { sample_rate, channels: out })
    }
}

/// A [`crate::ReaderOpener`] for standalone audio files. The first bytes decide: a WAV, AIFF, FLAC
/// or CAF file, or an Ogg file of audio streams only, is opened here, and a damaged one is an error.
/// A raw MPEG audio, ADTS or AC-3 stream (whose frame sync other data can match), or a file whose
/// bytes name no format but whose extension names one of these, is taken only when it decodes.
/// Anything else, and a format this build does not decode, is `None`, for the next opener.
pub fn reader_opener(name: &str, head: &[u8], reader: &SharedBytes) -> Option<Result<SharedSource>> {
    let open = || AudioFileSource::open(name, reader.clone()).map(|s| Arc::new(s) as SharedSource);
    match craft_audio::detect_container(head, None) {
        Some(Container::Wav | Container::Aiff | Container::Flac | Container::Caf) => named(open()),
        Some(Container::Ogg) if ogg_audio(head) => named(open()),
        Some(Container::Adts | Container::MpegAudio | Container::Ac3) => decoded(open()),
        None if extension_names_audio(name) => decoded(open()),
        _ => None,
    }
}

/// A file whose bytes name its format: unsupported in this build is another opener's.
fn named(opened: Result<SharedSource>) -> Option<Result<SharedSource>> {
    match opened {
        Err(MediaError::Unsupported(_)) => None,
        opened => Some(opened),
    }
}

/// A file that may not be audio: ours only when it decodes (or the source failed a read).
fn decoded(opened: Result<SharedSource>) -> Option<Result<SharedSource>> {
    match opened {
        Ok(source) => Some(Ok(source)),
        Err(e @ MediaError::Io(_)) => Some(Err(e)),
        Err(_) => None,
    }
}

fn extension_names_audio(name: &str) -> bool {
    use Container::{Ac3, Adts, Aiff, Caf, Flac, MpegAudio, Ogg, Wav};
    let ext = Path::new(name).extension().and_then(|e| e.to_str());
    matches!(ext.and_then(|e| craft_audio::detect_container(&[], Some(e))), Some(Wav | Aiff | Flac | Caf | Ogg | Adts | MpegAudio | Ac3))
}

/// Whether the Ogg file starting with `head` holds audio and no video: the first page of each of
/// its logical streams, all of which come first (RFC 3533 §4), starts an audio codec's
/// identification header (or a Skeleton header).
fn ogg_audio(head: &[u8]) -> bool {
    const AUDIO: [&[u8]; 4] = [b"OpusHead", b"\x01vorbis", b"\x7fFLAC", b"Speex   "];
    let mut at = 0usize;
    let mut audio = false;
    // A page: "OggS", version, flags (0x02: beginning of a stream), ..., segment count at 26,
    // then the segment table and the data.
    while let Some(page) = head.get(at..).filter(|p| p.starts_with(b"OggS") && p.get(5).is_some_and(|f| f & 0x02 != 0)) {
        let Some(&segments) = page.get(26) else { break };
        let data_at = 27 + usize::from(segments);
        let Some(table) = page.get(27..data_at) else { break };
        let first = page.get(data_at..).unwrap_or_default();
        if AUDIO.iter().any(|id| first.starts_with(id)) {
            audio = true;
        } else if !first.starts_with(b"fishead\0") {
            return false;
        }
        at = at.saturating_add(data_at).saturating_add(table.iter().map(|&s| usize::from(s)).sum());
    }
    audio
}
