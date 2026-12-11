//! Waveform overviews saved beside a session, so it opens without reading every sample again.
//!
//! A [`PeakBuilder`] sums up a source's samples into [`PeakLevels`]: level 0 keeps the min, max
//! and mean square of each run of `frames_per_bucket` frames per channel, and each following level
//! merges `fanout` buckets of the level below, until a level has one bucket. [`PeakLevels::write_to`]
//! saves them with the identity of the source they came from; [`PeakFile::open`] reads that file
//! back only if the identity still matches, and [`PeakFile::read`] reads any run of buckets of any
//! level without loading the rest of the file.
//!
//! The file is a cache: anything wrong with it is an error, never a guess. A caller that gets an
//! error builds the overview from the source again and overwrites the file. Write to a temporary
//! name and rename it over the old file, so a crash part-way never leaves a file that looks whole.
//!
//! # Format, version 1
//!
//! All numbers are little-endian. A *bucket* is three `f32` per channel, channel after channel:
//! min, max and mean square of the frames it covers. Non-finite samples (NaN, ±∞) are left out of
//! min and max and count as 0 in the mean square. A bucket with no finite sample stores min and max
//! 0; a coarser bucket takes its min and max only from the finer buckets that had a finite sample,
//! so such a bucket never adds a 0 to them. A mean square past the largest `f32` is stored as the
//! largest `f32`; coarser levels are summed from the exact squares, so they saturate only where
//! their own mean square does.
//!
//! | Offset | Size | Field |
//! |---|---|---|
//! | 0 | 8 | Magic `CRFTPEAK` |
//! | 8 | 2 | Version, 1 |
//! | 10 | 2 | Header length, 96 |
//! | 12 | 4 | Flags, 0 (a reader refuses any other value) |
//! | 16 | 8 | Source file length in bytes |
//! | 24 | 8 | Source modification time: seconds since the Unix epoch (`i64`) |
//! | 32 | 4 | Its nanoseconds (below 10⁹), or `0xFFFF_FFFF` when unknown (seconds are then 0) |
//! | 36 | 4 | Source sample rate |
//! | 40 | 8 | Source fingerprint ([`fingerprint`]) |
//! | 48 | 8 | Source frames |
//! | 56 | 2 | Channels |
//! | 58 | 2 | Fanout |
//! | 60 | 4 | Frames per level-0 bucket |
//! | 64 | 4 | Buckets per checksum chunk |
//! | 68 | 4 | Level count |
//! | 72 | 8 | Length of this file in bytes |
//! | 80 | 8 | Checksum of the chunk table |
//! | 88 | 8 | Checksum of bytes 0 to 87 |
//! | 96 | 8 × chunks | Chunk table: the checksum of each chunk, level 0 first |
//! | … | | Bucket data, level 0 first, buckets in order |
//!
//! Everything after the header follows from it: level `k` has buckets of
//! `frames_per_bucket × fanoutᵏ` frames and `⌈frames ÷ that⌉` buckets; each level is cut into
//! chunks of *buckets per chunk* buckets (the last one shorter), and each chunk has its own
//! checksum, so a read checks only the chunks it touches. The stored level count and file length
//! must equal the derived ones. Checksums are 64-bit FNV-1a; they catch damage, not forgery.

use std::io::{self, Read, Seek, SeekFrom, Write};
use std::time::{SystemTime, UNIX_EPOCH};

/// The first 8 bytes of a peak file.
pub const MAGIC: [u8; 8] = *b"CRFTPEAK";
/// The format version this module writes and reads.
pub const VERSION: u16 = 1;
/// Most channels a peak file may have.
pub const MAX_CHANNELS: u16 = 256;
/// Most levels a peak file may have.
pub const MAX_LEVELS: usize = 64;
/// Largest peak file this module writes or opens.
pub const MAX_FILE_BYTES: u64 = 16 << 30;
/// Largest chunk table [`PeakFile::open`] reads.
pub const MAX_TABLE_BYTES: u64 = 32 << 20;
/// Most bucket bytes one [`PeakFile::read`] returns.
pub const MAX_READ_BYTES: u64 = 64 << 20;
/// Most buckets in one checksum chunk.
pub const MAX_CHUNK_BUCKETS: u32 = 4096;
/// Bytes [`fingerprint`] reads from each end of the source.
pub const FINGERPRINT_SPAN: u64 = 64 * 1024;

const HEADER_LEN: usize = 96;
const BUCKET_BYTES: u64 = 12;
const CHUNK_BUCKETS: u32 = 1024;
const UNKNOWN_NANOS: u32 = u32::MAX;

/// Why a peak file could not be written or used.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum PeakFileError {
    /// The file does not start with [`MAGIC`].
    #[error("not a peak file")]
    NotPeakFile,
    /// The file is of a format version this module does not read.
    #[error("peak file version {0} is not supported")]
    UnsupportedVersion(u16),
    /// The file was made from a different source, or from this one before it changed.
    #[error("the peak file was made from a different source")]
    Stale,
    /// The file ends before the data its header describes.
    #[error("the peak file is truncated")]
    Truncated,
    /// The file is damaged or inconsistent.
    #[error("the peak file is corrupt: {0}")]
    Corrupt(&'static str),
    /// The request or the file is over one of this module's limits.
    #[error("too large: {0}")]
    TooLarge(&'static str),
    /// A caller's argument does not fit the overview.
    #[error("invalid argument: {0}")]
    Invalid(&'static str),
    /// Reading or writing failed.
    #[error(transparent)]
    Io(io::Error),
}

impl From<io::Error> for PeakFileError {
    fn from(e: io::Error) -> Self {
        if e.kind() == io::ErrorKind::UnexpectedEof { PeakFileError::Truncated } else { PeakFileError::Io(e) }
    }
}

type Result<T> = std::result::Result<T, PeakFileError>;

/// What a peak file was made from. Two identities are equal only when every field is: the file's
/// length, modification time and [`fingerprint`], and the sample rate, channel count and frame
/// count it decodes to. Nothing in it depends on the source's path, so a session moved with its
/// media keeps its peak files.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SourceIdentity {
    file_len: u64,
    modified: Option<(i64, u32)>,
    fingerprint: u64,
    sample_rate: u32,
    channels: u16,
    frames: u64,
}

impl SourceIdentity {
    /// The identity of a source from its parts. `modified` is the file's modification time, or
    /// `None` where the platform has none.
    pub fn new(file_len: u64, modified: Option<SystemTime>, fingerprint: u64, sample_rate: u32, channels: u16, frames: u64) -> Self {
        SourceIdentity { file_len, modified: modified.map(time_parts), fingerprint, sample_rate, channels, frames }
    }

    /// The identity of the source file `file`: its length and [`fingerprint`] read from it, the
    /// rest as given.
    pub fn of_file<R: Read + Seek>(file: &mut R, modified: Option<SystemTime>, sample_rate: u32, channels: u16, frames: u64) -> io::Result<Self> {
        let file_len = file.seek(SeekFrom::End(0))?;
        let print = fingerprint(file)?;
        Ok(SourceIdentity::new(file_len, modified, print, sample_rate, channels, frames))
    }

    /// The source file's length in bytes.
    pub fn file_len(&self) -> u64 {
        self.file_len
    }

    /// The source's fingerprint.
    pub fn fingerprint(&self) -> u64 {
        self.fingerprint
    }

    /// The source's sample rate.
    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    /// The source's channel count.
    pub fn channels(&self) -> u16 {
        self.channels
    }

    /// The source's length in frames.
    pub fn frames(&self) -> u64 {
        self.frames
    }
}

/// Seconds and nanoseconds since the Unix epoch, nanoseconds always forward from the seconds.
fn time_parts(t: SystemTime) -> (i64, u32) {
    match t.duration_since(UNIX_EPOCH) {
        Ok(d) => (i64::try_from(d.as_secs()).unwrap_or(i64::MAX), d.subsec_nanos()),
        Err(e) => {
            let d = e.duration();
            let secs = i64::try_from(d.as_secs()).unwrap_or(i64::MAX);
            match d.subsec_nanos() {
                0 => (secs.saturating_neg(), 0),
                n => (secs.saturating_neg().saturating_sub(1), 1_000_000_000 - n),
            }
        }
    }
}

/// A 64-bit fingerprint of a source file: its length and up to [`FINGERPRINT_SPAN`] bytes from each
/// end. It reads at most twice that, however long the file, and changes when a header, the start
/// or the end of the audio changes; the modification time in [`SourceIdentity`] catches the rest.
pub fn fingerprint<R: Read + Seek>(file: &mut R) -> io::Result<u64> {
    let len = file.seek(SeekFrom::End(0))?;
    let mut hash = Fnv::new();
    hash.write(&len.to_le_bytes());
    let head = len.min(FINGERPRINT_SPAN);
    let tail = (len - head).min(FINGERPRINT_SPAN);
    let mut buf = vec![0u8; FINGERPRINT_SPAN as usize];
    for (at, n) in [(0, head), (len - tail, tail)] {
        let part = buf.get_mut(..n as usize).unwrap_or_default();
        file.seek(SeekFrom::Start(at))?;
        file.read_exact(part)?;
        hash.write(part);
    }
    Ok(hash.finish())
}

/// 64-bit FNV-1a.
struct Fnv(u64);

impl Fnv {
    fn new() -> Self {
        Fnv(0xcbf2_9ce4_8422_2325)
    }

    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 = (self.0 ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3);
        }
    }

    fn finish(&self) -> u64 {
        self.0
    }

    fn of(bytes: &[u8]) -> u64 {
        let mut h = Fnv::new();
        h.write(bytes);
        h.finish()
    }
}

/// What one bucket sums up for one channel.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct PeakBucket {
    /// Lowest finite sample, or 0 when the bucket has none (a coarser level does not take that 0
    /// for a sample).
    pub min: f32,
    /// Highest finite sample, or 0 when the bucket has none.
    pub max: f32,
    /// Mean of the squares of the bucket's samples; non-finite samples count as 0. A mean square
    /// past the largest `f32` (samples beyond about 1.8 × 10¹⁹) is stored as the largest `f32`.
    pub mean_square: f32,
}

impl PeakBucket {
    /// The bucket's RMS level.
    pub fn rms(self) -> f32 {
        self.mean_square.max(0.0).sqrt()
    }

    fn is_valid(self) -> bool {
        self.min.is_finite() && self.max.is_finite() && self.min <= self.max && self.mean_square.is_finite() && self.mean_square >= 0.0
    }

    fn encode(self, out: &mut Vec<u8>) {
        for v in [self.min, self.max, self.mean_square] {
            out.extend_from_slice(&v.to_le_bytes());
        }
    }

    fn decode(b: &[u8]) -> Option<PeakBucket> {
        let f = |i: usize| b.get(i..i + 4).and_then(|s| s.try_into().ok()).map(f32::from_le_bytes);
        Some(PeakBucket { min: f(0)?, max: f(4)?, mean_square: f(8)? })
    }
}

/// How a [`PeakBuilder`] lays out its levels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PeakOptions {
    frames_per_bucket: u32,
    fanout: u16,
}

impl Default for PeakOptions {
    /// 256 frames per level-0 bucket and 8 buckets per bucket of the next level. With the coarser
    /// levels that is 12 × 8/7 ÷ 256 ≈ 0.054 bytes per channel per frame (0.107 for stereo), about
    /// 1/75 of the decoded `f32` samples.
    fn default() -> Self {
        PeakOptions { frames_per_bucket: 256, fanout: 8 }
    }
}

impl PeakOptions {
    /// Frames per level-0 bucket, from 16 to 2²⁰.
    pub fn with_frames_per_bucket(mut self, frames: u32) -> Self {
        self.frames_per_bucket = frames;
        self
    }

    /// Buckets of one level merged into one bucket of the next, from 2 to 64.
    pub fn with_fanout(mut self, fanout: u16) -> Self {
        self.fanout = fanout;
        self
    }

    fn check(self) -> Result<()> {
        if !(16..=1 << 20).contains(&self.frames_per_bucket) {
            return Err(PeakFileError::Invalid("frames per bucket must be from 16 to 2^20"));
        }
        if !(2..=64).contains(&self.fanout) {
            return Err(PeakFileError::Invalid("fanout must be from 2 to 64"));
        }
        Ok(())
    }
}

/// Where each level of a peak file lies; it follows from the header alone.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Layout {
    channels: u16,
    frames: u64,
    options: PeakOptions,
    chunk: u32,
    levels: Vec<LevelInfo>,
    chunks: u64,
    len: u64,
}

/// One level of an overview.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LevelInfo {
    /// Frames each bucket of this level covers (the last bucket may cover fewer).
    pub frames_per_bucket: u64,
    /// Buckets in this level.
    pub buckets: u64,
    offset: u64,
    first_chunk: u64,
}

impl Layout {
    fn derive(channels: u16, frames: u64, options: PeakOptions, chunk: u32) -> Result<Layout> {
        if channels == 0 || channels > MAX_CHANNELS {
            return Err(PeakFileError::Invalid("channel count must be from 1 to 256"));
        }
        options.check()?;
        if chunk == 0 || chunk > MAX_CHUNK_BUCKETS {
            return Err(PeakFileError::Invalid("buckets per chunk must be from 1 to 4096"));
        }
        let bucket_bytes = BUCKET_BYTES * u64::from(channels);
        let mut levels = Vec::new();
        let mut per = u64::from(options.frames_per_bucket);
        let (mut chunks, mut data) = (0u64, 0u64);
        while frames > 0 && levels.last().is_none_or(|l: &LevelInfo| l.buckets > 1) {
            if levels.len() == MAX_LEVELS {
                return Err(PeakFileError::TooLarge("more levels than a peak file may have"));
            }
            let buckets = frames.div_ceil(per);
            levels.push(LevelInfo { frames_per_bucket: per, buckets, offset: data, first_chunk: chunks });
            chunks = chunks.checked_add(buckets.div_ceil(u64::from(chunk))).ok_or_else(too_large)?;
            data = buckets.checked_mul(bucket_bytes).and_then(|b| data.checked_add(b)).filter(|&d| d <= MAX_FILE_BYTES).ok_or_else(too_large)?;
            per = per.saturating_mul(u64::from(options.fanout));
        }
        let table = chunks.checked_mul(8).filter(|&t| t <= MAX_TABLE_BYTES).ok_or(PeakFileError::TooLarge("the chunk table is over its limit"))?;
        let start = HEADER_LEN as u64 + table;
        let len = start.checked_add(data).filter(|&l| l <= MAX_FILE_BYTES).ok_or_else(too_large)?;
        for level in &mut levels {
            level.offset += start;
        }
        Ok(Layout { channels, frames, options, chunk, levels, chunks, len })
    }

    fn bucket_bytes(&self) -> u64 {
        BUCKET_BYTES * u64::from(self.channels)
    }

    /// Frames bucket `i` of a level of `per` frames per bucket covers.
    fn frames_in(&self, per: u64, i: u64) -> u64 {
        per.min(self.frames.saturating_sub(i.saturating_mul(per)))
    }

    /// The buckets `[first, end)` of chunk `c` of `level`.
    fn chunk_range(&self, level: &LevelInfo, c: u64) -> (u64, u64) {
        let first = c * u64::from(self.chunk);
        (first, (first + u64::from(self.chunk)).min(level.buckets))
    }
}

#[derive(Debug, Clone, Copy)]
struct Acc {
    min: f32,
    max: f32,
    squares: f64,
}

impl Acc {
    const EMPTY: Acc = Acc { min: f32::INFINITY, max: f32::NEG_INFINITY, squares: 0.0 };

    fn add(&mut self, s: f32) {
        if s.is_finite() {
            self.min = self.min.min(s);
            self.max = self.max.max(s);
            self.squares += f64::from(s) * f64::from(s);
        }
    }

    fn bucket(self, frames: u64) -> PeakBucket {
        let (min, max) = if self.min > self.max { (0.0, 0.0) } else { (self.min, self.max) };
        PeakBucket { min, max, mean_square: mean_square(self.squares, frames) }
    }
}

fn mean_square(squares: f64, frames: u64) -> f32 {
    (squares / frames.max(1) as f64).min(f64::from(f32::MAX)) as f32
}

fn too_large() -> PeakFileError {
    PeakFileError::TooLarge("the overview is over the peak file size limit")
}

/// Make room for `n` more items, or say the overview is too large instead of panicking.
fn reserve<T>(v: &mut Vec<T>, n: usize) -> Result<()> {
    v.try_reserve(n).map_err(|_| too_large())
}

/// What a builder keeps of each bucket to sum the next level from.
#[derive(Debug, Clone, Copy)]
struct Sums {
    /// Sum of the squares of the bucket's finite samples.
    squares: f64,
    /// Whether the bucket saw a finite sample.
    finite: bool,
}

/// Builds the overview of a source from its samples, in one pass and in pieces of any size.
#[derive(Debug, Clone)]
pub struct PeakBuilder {
    channels: u16,
    options: PeakOptions,
    level0: Vec<PeakBucket>,
    /// Per level-0 bucket, kept only while building: what coarser levels are summed from.
    sums: Vec<Sums>,
    acc: Vec<Acc>,
    filled: u64,
    frames: u64,
    max_bytes: u64,
    /// Set when a flush fails: the frames counted no longer match the buckets kept.
    failed: bool,
}

impl PeakBuilder {
    /// A builder for a source of `channels` channels.
    pub fn new(channels: u16, options: PeakOptions) -> Result<PeakBuilder> {
        Layout::derive(channels, 0, options, CHUNK_BUCKETS)?;
        Ok(PeakBuilder {
            channels,
            options,
            level0: Vec::new(),
            sums: Vec::new(),
            acc: vec![Acc::EMPTY; usize::from(channels)],
            filled: 0,
            frames: 0,
            max_bytes: MAX_FILE_BYTES,
            failed: false,
        })
    }

    /// A lower size limit, so tests can reach it.
    #[cfg(test)]
    pub(crate) fn with_max_bytes(mut self, bytes: u64) -> Self {
        self.max_bytes = bytes;
        self
    }

    /// Frames pushed so far.
    pub fn frames(&self) -> u64 {
        self.frames
    }

    /// Add the next frames, one slice per channel, all of one length. Once a push has failed for
    /// lack of room, every later push and [`PeakBuilder::finish`] fails too.
    pub fn push_planar(&mut self, channels: &[&[f32]]) -> Result<()> {
        self.check_not_failed()?;
        if channels.len() != usize::from(self.channels) {
            return Err(PeakFileError::Invalid("one slice per channel"));
        }
        let n = channels.first().map_or(0, |c| c.len());
        if channels.iter().any(|c| c.len() != n) {
            return Err(PeakFileError::Invalid("every channel's slice must be as long"));
        }
        for i in 0..n {
            for (acc, ch) in self.acc.iter_mut().zip(channels) {
                acc.add(ch.get(i).copied().unwrap_or(0.0));
            }
            self.advance()?;
        }
        Ok(())
    }

    /// Add the next frames, channels interleaved. Once a push has failed for lack of room, every
    /// later push and [`PeakBuilder::finish`] fails too.
    pub fn push_interleaved(&mut self, samples: &[f32]) -> Result<()> {
        self.check_not_failed()?;
        let ch = usize::from(self.channels);
        if !samples.len().is_multiple_of(ch) {
            return Err(PeakFileError::Invalid("interleaved samples must be whole frames"));
        }
        for frame in samples.chunks_exact(ch) {
            for (acc, &s) in self.acc.iter_mut().zip(frame) {
                acc.add(s);
            }
            self.advance()?;
        }
        Ok(())
    }

    fn advance(&mut self) -> Result<()> {
        self.filled += 1;
        self.frames += 1;
        if self.filled < u64::from(self.options.frames_per_bucket) {
            return Ok(());
        }
        let flushed = self.flush();
        self.failed = flushed.is_err();
        flushed
    }

    fn check_not_failed(&self) -> Result<()> {
        if self.failed { Err(PeakFileError::TooLarge("an earlier push ran out of room; start a new builder")) } else { Ok(()) }
    }

    fn flush(&mut self) -> Result<()> {
        let bytes = (self.level0.len() as u64 / u64::from(self.channels) + 1) * BUCKET_BYTES * u64::from(self.channels);
        if bytes > self.max_bytes {
            return Err(too_large());
        }
        // Grow by `try_reserve`: on a 32-bit target memory runs out well before the size limit.
        let ch = usize::from(self.channels);
        reserve(&mut self.level0, ch)?;
        reserve(&mut self.sums, ch)?;
        let filled = self.filled;
        self.level0.extend(self.acc.iter().map(|a| a.bucket(filled)));
        self.sums.extend(self.acc.iter().map(|a| Sums { squares: a.squares, finite: a.min <= a.max }));
        self.acc.fill(Acc::EMPTY);
        self.filled = 0;
        Ok(())
    }

    /// The overview of every frame pushed.
    pub fn finish(mut self) -> Result<PeakLevels> {
        self.check_not_failed()?;
        if self.filled > 0 {
            self.flush()?;
        }
        let layout = Layout::derive(self.channels, self.frames, self.options, CHUNK_BUCKETS)?;
        let ch = usize::from(self.channels);
        let fanout = usize::from(self.options.fanout);
        // Coarser buckets sum the exact squares of the buckets below, not their stored (and
        // possibly saturated) mean squares, and take extremes only from buckets that saw a finite
        // sample.
        let mut sums = std::mem::take(&mut self.sums);
        // An empty source has no levels, not one empty level, as when it is read back.
        let mut levels = if layout.levels.is_empty() { Vec::new() } else { vec![self.level0] };
        for parent in layout.levels.iter().skip(1) {
            let Some(below) = levels.last() else { break };
            let n = usize::try_from(parent.buckets).ok().and_then(|b| b.checked_mul(ch)).ok_or_else(too_large)?;
            let (mut up, mut up_sums) = (Vec::new(), Vec::new());
            reserve(&mut up, n)?;
            reserve(&mut up_sums, n)?;
            for (j, (group, group_sums)) in below.chunks(fanout * ch).zip(sums.chunks(fanout * ch)).enumerate() {
                for c in 0..ch {
                    let mut acc = Acc::EMPTY;
                    for (b, s) in group.iter().zip(group_sums).skip(c).step_by(ch) {
                        if s.finite {
                            acc.min = acc.min.min(b.min);
                            acc.max = acc.max.max(b.max);
                        }
                        acc.squares += s.squares;
                    }
                    up_sums.push(Sums { squares: acc.squares, finite: acc.min <= acc.max });
                    up.push(acc.bucket(layout.frames_in(parent.frames_per_bucket, j as u64)));
                }
            }
            levels.push(up);
            sums = up_sums;
        }
        Ok(PeakLevels { layout, levels })
    }
}

/// A source's overview in memory.
#[derive(Debug, Clone, PartialEq)]
pub struct PeakLevels {
    layout: Layout,
    levels: Vec<Vec<PeakBucket>>,
}

impl PeakLevels {
    /// The source's channel count.
    pub fn channels(&self) -> u16 {
        self.layout.channels
    }

    /// The source's length in frames.
    pub fn frames(&self) -> u64 {
        self.layout.frames
    }

    /// The levels, finest first; none for an empty source.
    pub fn levels(&self) -> &[LevelInfo] {
        &self.layout.levels
    }

    /// The buckets of `level`, channels interleaved, or `None` past the last level.
    pub fn level(&self, level: usize) -> Option<&[PeakBucket]> {
        self.levels.get(level).map(Vec::as_slice)
    }

    /// The coarsest level whose buckets cover at most `frames_per_column` frames, or `None` when
    /// even level 0 is coarser and the samples themselves should be drawn.
    pub fn level_for(&self, frames_per_column: f64) -> Option<usize> {
        level_for(&self.layout, frames_per_column)
    }

    /// Save the overview as a peak file of `source`, which must have its channel and frame counts.
    pub fn write_to<W: Write>(&self, source: &SourceIdentity, mut w: W) -> Result<()> {
        let l = &self.layout;
        if source.channels != l.channels || source.frames != l.frames {
            return Err(PeakFileError::Invalid("the source's channel and frame counts must be the overview's"));
        }
        let mut table = Vec::with_capacity(l.chunks as usize * 8);
        let mut buf = Vec::new();
        self.each_chunk(&mut buf, |bytes| {
            table.extend_from_slice(&Fnv::of(bytes).to_le_bytes());
            Ok(())
        })?;
        w.write_all(&header(source, l, Fnv::of(&table)))?;
        w.write_all(&table)?;
        self.each_chunk(&mut buf, |bytes| w.write_all(bytes).map_err(PeakFileError::from))?;
        w.flush()?;
        Ok(())
    }

    fn each_chunk(&self, buf: &mut Vec<u8>, mut f: impl FnMut(&[u8]) -> Result<()>) -> Result<()> {
        let per = chunk_entries(&self.layout);
        for buckets in &self.levels {
            for chunk in buckets.chunks(per) {
                buf.clear();
                chunk.iter().for_each(|b| b.encode(buf));
                f(buf)?;
            }
        }
        Ok(())
    }
}

/// Buckets of all channels in one chunk.
fn chunk_entries(l: &Layout) -> usize {
    l.chunk as usize * usize::from(l.channels)
}

fn level_for(l: &Layout, frames_per_column: f64) -> Option<usize> {
    l.levels.iter().rposition(|level| level.frames_per_bucket as f64 <= frames_per_column)
}

fn header(source: &SourceIdentity, l: &Layout, table_sum: u64) -> [u8; HEADER_LEN] {
    let mut h = [0u8; HEADER_LEN];
    let (secs, nanos) = source.modified.unwrap_or((0, UNKNOWN_NANOS));
    let fields: [(usize, &[u8]); 17] = [
        (0, &MAGIC),
        (8, &VERSION.to_le_bytes()),
        (10, &(HEADER_LEN as u16).to_le_bytes()),
        (12, &0u32.to_le_bytes()),
        (16, &source.file_len.to_le_bytes()),
        (24, &secs.to_le_bytes()),
        (32, &nanos.to_le_bytes()),
        (36, &source.sample_rate.to_le_bytes()),
        (40, &source.fingerprint.to_le_bytes()),
        (48, &l.frames.to_le_bytes()),
        (56, &l.channels.to_le_bytes()),
        (58, &l.options.fanout.to_le_bytes()),
        (60, &l.options.frames_per_bucket.to_le_bytes()),
        (64, &l.chunk.to_le_bytes()),
        (68, &(l.levels.len() as u32).to_le_bytes()),
        (72, &l.len.to_le_bytes()),
        (80, &table_sum.to_le_bytes()),
    ];
    for (at, bytes) in fields {
        if let Some(dst) = h.get_mut(at..at + bytes.len()) {
            dst.copy_from_slice(bytes);
        }
    }
    let sum = Fnv::of(h.get(..88).unwrap_or_default());
    if let Some(dst) = h.get_mut(88..96) {
        dst.copy_from_slice(&sum.to_le_bytes());
    }
    h
}

fn field<const N: usize>(h: &[u8], at: usize) -> [u8; N] {
    h.get(at..at + N).and_then(|s| s.try_into().ok()).unwrap_or([0; N])
}

/// A peak file opened for reading; only a file that matches its source and is whole opens.
#[derive(Debug)]
pub struct PeakFile<R> {
    reader: R,
    source: SourceIdentity,
    layout: Layout,
    sums: Vec<u64>,
}

impl<R: Read + Seek> PeakFile<R> {
    /// Open the peak file in `reader` if it was made from `expected`. It reads the header and the
    /// chunk table (at most [`MAX_TABLE_BYTES`]) and checks both, the file's length and the
    /// source's identity; bucket data is checked as [`PeakFile::read`] reads it.
    pub fn open(mut reader: R, expected: &SourceIdentity) -> Result<PeakFile<R>> {
        reader.seek(SeekFrom::Start(0))?;
        let mut h = [0u8; HEADER_LEN];
        let got = read_up_to(&mut reader, &mut h)?;
        if got < MAGIC.len() || h.get(..8) != Some(&MAGIC[..]) {
            return Err(if got < MAGIC.len() && h.get(..got) == MAGIC.get(..got) { PeakFileError::Truncated } else { PeakFileError::NotPeakFile });
        }
        let version = u16::from_le_bytes(field(&h, 8));
        if got >= 10 && version != VERSION {
            return Err(PeakFileError::UnsupportedVersion(version));
        }
        if got < HEADER_LEN {
            return Err(PeakFileError::Truncated);
        }
        if u64::from_le_bytes(field(&h, 88)) != Fnv::of(h.get(..88).unwrap_or_default()) {
            return Err(PeakFileError::Corrupt("header checksum"));
        }
        if usize::from(u16::from_le_bytes(field(&h, 10))) != HEADER_LEN || u32::from_le_bytes(field(&h, 12)) != 0 {
            return Err(PeakFileError::Corrupt("unknown header length or flags"));
        }
        let source = parse_source(&h)?;
        if source != *expected {
            return Err(PeakFileError::Stale);
        }
        // The real length first, so a cut or padded file is refused before anything is derived.
        let claimed = u64::from_le_bytes(field(&h, 72));
        let actual = reader.seek(SeekFrom::End(0))?;
        if actual < claimed {
            return Err(PeakFileError::Truncated);
        }
        if actual > claimed {
            return Err(PeakFileError::Corrupt("bytes after the end of the data"));
        }
        let options = PeakOptions { frames_per_bucket: u32::from_le_bytes(field(&h, 60)), fanout: u16::from_le_bytes(field(&h, 58)) };
        let layout = Layout::derive(source.channels, source.frames, options, u32::from_le_bytes(field(&h, 64))).map_err(|e| match e {
            PeakFileError::Invalid(why) => PeakFileError::Corrupt(why),
            e => e,
        })?;
        if u64::from(u32::from_le_bytes(field(&h, 68))) != layout.levels.len() as u64 || claimed != layout.len {
            return Err(PeakFileError::Corrupt("level count or file length disagrees with the header"));
        }
        let mut table = vec![0u8; layout.chunks as usize * 8];
        reader.seek(SeekFrom::Start(HEADER_LEN as u64))?;
        reader.read_exact(&mut table)?;
        if Fnv::of(&table) != u64::from_le_bytes(field(&h, 80)) {
            return Err(PeakFileError::Corrupt("chunk table checksum"));
        }
        let sums = table.as_chunks::<8>().0.iter().map(|&c| u64::from_le_bytes(c)).collect();
        Ok(PeakFile { reader, source, layout, sums })
    }

    /// The identity of the source the file was made from.
    pub fn source(&self) -> &SourceIdentity {
        &self.source
    }

    /// The levels, finest first; none for an empty source.
    pub fn levels(&self) -> &[LevelInfo] {
        &self.layout.levels
    }

    /// The coarsest level whose buckets cover at most `frames_per_column` frames, or `None` when
    /// even level 0 is coarser and the samples themselves should be drawn.
    pub fn level_for(&self, frames_per_column: f64) -> Option<usize> {
        level_for(&self.layout, frames_per_column)
    }

    /// Buckets `[first, first + count)` of `level`. It reads and checks only the chunks they fall
    /// in, and returns at most [`MAX_READ_BYTES`] of buckets.
    pub fn read(&mut self, level: usize, first: u64, count: u64) -> Result<PeakRun> {
        let l = &self.layout;
        let info = *l.levels.get(level).ok_or(PeakFileError::Invalid("no such level"))?;
        let end = first.checked_add(count).filter(|&e| e <= info.buckets).ok_or(PeakFileError::Invalid("buckets past the end of the level"))?;
        if count.saturating_mul(l.bucket_bytes()) > MAX_READ_BYTES {
            return Err(PeakFileError::TooLarge("read is over the read size limit"));
        }
        let ch = usize::from(l.channels);
        let mut buckets = Vec::with_capacity(count as usize * ch);
        if count == 0 {
            return Ok(PeakRun { channels: l.channels, first, buckets });
        }
        let mut buf = Vec::new();
        let chunk = u64::from(l.chunk);
        let (c0, c1) = (first / chunk, end.div_ceil(chunk));
        for c in c0..c1 {
            let (a, b) = l.chunk_range(&info, c);
            buf.resize(((b - a) * l.bucket_bytes()) as usize, 0);
            self.reader.seek(SeekFrom::Start(info.offset + a * l.bucket_bytes()))?;
            self.reader.read_exact(&mut buf)?;
            let sum = self.sums.get((info.first_chunk + c) as usize).copied();
            if sum != Some(Fnv::of(&buf)) {
                return Err(PeakFileError::Corrupt("chunk checksum"));
            }
            let (from, to) = (first.max(a) - a, end.min(b) - a);
            let bytes = buf.get((from * l.bucket_bytes()) as usize..(to * l.bucket_bytes()) as usize).unwrap_or_default();
            for raw in bytes.as_chunks::<{ BUCKET_BYTES as usize }>().0 {
                let bucket = PeakBucket::decode(raw).filter(|b| b.is_valid()).ok_or(PeakFileError::Corrupt("bucket values"))?;
                buckets.push(bucket);
            }
        }
        Ok(PeakRun { channels: l.channels, first, buckets })
    }

    /// The whole overview, if it fits in one read of every level.
    pub fn read_all(&mut self) -> Result<PeakLevels> {
        let mut levels = Vec::with_capacity(self.layout.levels.len());
        for i in 0..self.layout.levels.len() {
            let n = self.layout.levels.get(i).map_or(0, |l| l.buckets);
            levels.push(self.read(i, 0, n)?.buckets);
        }
        Ok(PeakLevels { layout: self.layout.clone(), levels })
    }
}

/// Fill `buf` as far as the reader goes; the count read.
fn read_up_to<R: Read>(r: &mut R, buf: &mut [u8]) -> io::Result<usize> {
    let mut got = 0;
    while let Some(rest) = buf.get_mut(got..).filter(|r| !r.is_empty()) {
        match r.read(rest) {
            Ok(0) => break,
            Ok(n) => got += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(got)
}

fn parse_source(h: &[u8]) -> Result<SourceIdentity> {
    let secs = i64::from_le_bytes(field(h, 24));
    let nanos = u32::from_le_bytes(field(h, 32));
    let modified = match nanos {
        UNKNOWN_NANOS if secs == 0 => None,
        n if n < 1_000_000_000 => Some((secs, n)),
        _ => return Err(PeakFileError::Corrupt("modification time")),
    };
    Ok(SourceIdentity {
        file_len: u64::from_le_bytes(field(h, 16)),
        modified,
        fingerprint: u64::from_le_bytes(field(h, 40)),
        sample_rate: u32::from_le_bytes(field(h, 36)),
        channels: u16::from_le_bytes(field(h, 56)),
        frames: u64::from_le_bytes(field(h, 48)),
    })
}

/// Buckets read from a peak file, channels interleaved.
#[derive(Debug, Clone, PartialEq)]
pub struct PeakRun {
    channels: u16,
    first: u64,
    buckets: Vec<PeakBucket>,
}

impl PeakRun {
    /// Index in its level of the first bucket.
    pub fn first(&self) -> u64 {
        self.first
    }

    /// Buckets in the run.
    pub fn len(&self) -> usize {
        self.buckets.len() / usize::from(self.channels.max(1))
    }

    /// Whether the run has no buckets.
    pub fn is_empty(&self) -> bool {
        self.buckets.is_empty()
    }

    /// Bucket `i` of the run for `channel`.
    pub fn get(&self, i: usize, channel: usize) -> Option<PeakBucket> {
        let ch = usize::from(self.channels);
        if channel >= ch {
            return None;
        }
        self.buckets.get(i.checked_mul(ch)?.checked_add(channel)?).copied()
    }

    /// Every bucket, channels interleaved.
    pub fn buckets(&self) -> &[PeakBucket] {
        &self.buckets
    }
}
