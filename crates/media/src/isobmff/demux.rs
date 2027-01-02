//! Demuxer: parses box structure lazily (headers + `moov`/`moof` only) and builds per-track sample tables.

use crate::isobmff::bytes::{BoxHeader, Cur, FourCc, boxes, find};
use crate::isobmff::codec::{CodecConfig, SampleEntry, parse_sample_entry};
use crate::isobmff::error::{Error, Result, invalid};
use crate::source::ByteSource;
use std::collections::HashMap;
use std::ops::Range;

/// Hard cap on the sample count of the whole file, all tracks and fragments (after PCM chunk merging).
const MAX_SAMPLES: usize = 1 << 26;
/// Bytes of file each sample needs beyond the first `MIN_SAMPLE_ALLOWANCE` samples. A [`Sample`]
/// takes 40 bytes of memory and a constant-size `stsz` or a `trun` without per-sample fields
/// describes one in a byte or none, so without this a file could make the sample tables about
/// 40 times its own size. A table-backed sample has a 4-byte `stsz` or `trun` entry.
const FILE_BYTES_PER_SAMPLE: u64 = 4;
/// Samples any file may hold, however short: 40 MiB of sample tables.
const MIN_SAMPLE_ALLOWANCE: usize = 1 << 20;
/// Hard cap on the size of an in-memory `moov`/`moof` box.
const MAX_HEADER_BOX: u64 = 1 << 30;
/// Most text all metadata entries may hold together; entries past it are dropped. One `keys`
/// name can be named by many `ilst` items, each a copy, so the file's size does not bound this.
const MAX_METADATA_BYTES: usize = 4 << 20;
/// What an entry costs beyond its text, so that empty entries are bounded too.
const METADATA_ENTRY_COST: usize = 64;

/// Largest sample built from a PCM chunk; larger chunks are split. Writers that put a whole
/// recording in one chunk would otherwise give samples past `u32::MAX` bytes.
const PCM_MAX_SAMPLE_BYTES: u64 = 1 << 24;

/// Frames in one piece of a split PCM chunk: whole units, at most `PCM_MAX_SAMPLE_BYTES`.
fn pcm_piece_frames(unit: u64, unit_bytes: u64) -> u64 {
    (PCM_MAX_SAMPLE_BYTES / unit_bytes.max(1)).max(1) * unit
}

/// What is left of the file-wide limits while tracks and fragments are parsed.
struct SampleBudget {
    /// Samples (what the file's length allows, at most `MAX_SAMPLES`, minus those already built).
    samples: usize,
    /// Bytes of file for samples whose count no table entry backs (constant-size `stsz`, `trun`
    /// without per-sample fields). Each such sample claims at least one byte, so a file can't
    /// describe more of them than it has bytes, however many tracks or fragments repeat the claim.
    implied_bytes: u64,
}

impl SampleBudget {
    fn new(file_len: u64) -> Self {
        let by_len = usize::try_from(file_len / FILE_BYTES_PER_SAMPLE).unwrap_or(usize::MAX);
        Self { samples: by_len.clamp(MIN_SAMPLE_ALLOWANCE, MAX_SAMPLES), implied_bytes: file_len }
    }

    fn take(&mut self, n: usize) -> Result<()> {
        self.samples = self.samples.checked_sub(n).ok_or(Error::TooLarge("sample count"))?;
        Ok(())
    }
}

/// One sample (access unit) of a track, in the track's media timescale.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Sample {
    /// Absolute byte offset in the file.
    pub offset: u64,
    /// Sample size in bytes.
    pub size: u32,
    /// Decode timestamp (raw media time, edit lists not applied).
    pub dts: i64,
    /// Presentation timestamp = dts + composition offset (raw media time).
    pub pts: i64,
    /// Duration in the media timescale.
    pub duration: u32,
    #[allow(missing_docs)]
    pub is_sync: bool,
    /// 1-based index into [`Track::entries`].
    pub description_index: u32,
}

impl Sample {
    /// Whether all its bytes lie in a file `len` bytes long.
    fn is_in_file(&self, len: u64) -> bool {
        self.offset.checked_add(u64::from(self.size)).is_some_and(|end| end <= len)
    }
}

/// One edit list entry (`elst`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Edit {
    /// Duration of this edit in the movie timescale.
    pub segment_duration: u64,
    /// Start time within the media (track timescale); `-1` marks an empty edit.
    pub media_time: i64,
    /// Media rate as 16.16 fixed point (0x0001_0000 = normal speed, 0 = dwell).
    pub media_rate: i32,
}

/// Broad classification of a track by its handler.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrackKind {
    #[allow(missing_docs)]
    Video,
    #[allow(missing_docs)]
    Audio,
    #[allow(missing_docs)]
    Timecode,
    #[allow(missing_docs)]
    Subtitle,
    /// Any other handler type.
    Other,
}

/// A sample-to-group mapping (`sbgp`) with the matching descriptions (`sgpd`) kept raw.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct SampleGroup {
    /// Four-character grouping type from `sbgp`/`sgpd` (for example `roll`).
    pub grouping_type: FourCc,
    /// (sample_count, group_description_index) runs.
    pub runs: Vec<(u32, u32)>,
    /// Raw description entries from `sgpd`.
    pub descriptions: Vec<Vec<u8>>,
}

/// Seconds from 1904-01-01, where the creation times of ISO BMFF and QuickTime files count from, to
/// 1970-01-01, where Unix time does.
pub const SECONDS_FROM_1904_TO_1970: u64 = 2_082_844_800;

/// A demuxed track.
#[derive(Clone, Debug, PartialEq)]
pub struct Track {
    /// Track ID from `tkhd`, unique within the file.
    pub id: u32,
    #[allow(missing_docs)]
    pub kind: TrackKind,
    /// Handler type from `hdlr` (for example `vide`, `soun`).
    pub handler: FourCc,
    /// Handler name string from `hdlr`.
    pub handler_name: String,
    /// Track title from `trak/udta/name` (the stream `title` ffmpeg/OBS write), when the
    /// file carries one: distinct from the handler name, which is usually a stock string
    /// like `SoundHandler` on every track.
    pub name: Option<String>,
    /// Media timescale (`mdhd`).
    pub timescale: u32,
    /// Media duration in the media timescale (`mdhd`; for fragmented files, at least that of the
    /// samples, and for one cut short, up to where the samples it holds stop being shown).
    pub duration: u64,
    /// Track duration in the movie timescale (`tkhd`).
    pub tkhd_duration: u64,
    /// ISO 639-2/T language code (e.g. `und`, `eng`).
    pub language: String,
    /// `tkhd` presentation size (16.16 fixed point converted to integer pixels, rounded down).
    pub width: u32,
    /// `tkhd` presentation height in integer pixels (same conversion as `width`).
    pub height: u32,
    /// `tkhd` enabled flag.
    pub enabled: bool,
    /// `tkhd` alternate group; tracks that share a non-zero value are alternatives of each other.
    pub alternate_group: u16,
    /// `tkhd` volume (8.8 fixed point).
    pub volume: i16,
    /// `tkhd` transformation matrix.
    pub matrix: [i32; 9],
    /// Sample entries from `stsd`. [`Sample::description_index`] is 1-based into this list.
    pub entries: Vec<SampleEntry>,
    /// All samples of the track in decode order, as the file lists them: those a file cut short
    /// lost may be among them ([`Track::held_samples`]).
    pub samples: Vec<Sample>,
    /// Edit list entries from `elst`; empty when the track has none.
    pub edits: Vec<Edit>,
    /// Offset to add to raw pts to get presentation time (track timescale), derived from the
    /// leading empty edits and the first non-empty edit's `media_time`.
    pub edit_offset: i64,
    /// Track references (`tref`): (type, track ids).
    pub references: Vec<(FourCc, Vec<u32>)>,
    /// Raw `sdtp` bytes (one per sample) if present.
    pub sdtp: Vec<u8>,
    /// Sample groups (`sbgp` with matching `sgpd`) of the track.
    pub sample_groups: Vec<SampleGroup>,
    /// True if uncompressed audio samples were merged into one [`Sample`] per chunk (several for a
    /// large chunk, and two for one the file ends inside: its whole frames in the file, and the rest).
    pub pcm_chunked: bool,
    /// How many samples [`Track::held_samples`] gives.
    held: usize,
    sync_index: Vec<u32>,
    /// The held samples in presentation order; all samples when the file holds none.
    pts_order: Vec<u32>,
    /// Per entry: the MPEG audio codec its first sample's frame header names, for the
    /// [`CodecConfig::Mp3`] entries, which name no layer themselves.
    mpeg_audio: Vec<Option<crate::CodecId>>,
}

impl Track {
    /// The first sample entry's codec configuration. A decoder of the track takes
    /// [`Track::decoded_entry`], which can be another.
    pub fn codec(&self) -> Option<&CodecConfig> {
        self.entries.first().map(|e| &e.codec)
    }

    /// What a decoder needs for this track, in the container-neutral form the codec crates take:
    /// [`Track::codec_params_for`] the [`decoded_entry`](Track::decoded_entry). A track whose
    /// samples use more than one description ([`Track::has_mixed_descriptions`]) needs
    /// `codec_params_for` per sample.
    pub fn codec_params(&self) -> crate::CodecParams {
        self.codec_params_for(self.decoded_index())
    }

    /// The sample description [`Track::codec_params`] describes, so the one a decoder of the
    /// track takes: the first sample's ([`Sample::description_index`]), or the first entry for a
    /// track without samples or when that index names no entry. A stream's size, colour or Dolby
    /// Vision configuration is described from this entry: the first entry can belong to samples
    /// that are never decoded. A track whose samples use more than one description
    /// ([`Track::has_mixed_descriptions`]) needs the entry per sample: this one describes only the
    /// samples that name it, and another sample's is the entry its `description_index` names in
    /// [`Track::entries`].
    pub fn decoded_entry(&self) -> Option<&SampleEntry> {
        self.entries.get(self.decoded_index() as usize - 1)
    }

    /// [`Track::decoded_entry`]'s 1-based index, 1 when there is none.
    fn decoded_index(&self) -> u32 {
        let first = self.samples.first().map(|s| s.description_index);
        first.filter(|&i| i >= 1 && i as usize <= self.entries.len()).unwrap_or(1)
    }

    /// What a decoder needs for the samples whose [`Sample::description_index`] is
    /// `description_index` (1-based, into [`Track::entries`]); [`crate::CodecId::Unknown`] when
    /// there is no such entry.
    pub fn codec_params_for(&self, description_index: u32) -> crate::CodecParams {
        let Some(entry) = description_index.checked_sub(1).and_then(|i| self.entries.get(i as usize)) else {
            return crate::CodecParams::new(crate::CodecId::Unknown);
        };
        let codec = &entry.codec;
        let id = self.mpeg_audio.get(description_index as usize - 1).copied().flatten().unwrap_or(codec.codec_id());
        let mut p = crate::CodecParams::new(id).with_extradata(codec.extradata()).with_tag(entry.format.0);
        if let Some(v) = &entry.video {
            p = p.with_size(u32::from(v.width), u32::from(v.height));
        }
        if let Some(pal) = entry.palette() {
            p = p.with_palette(pal.to_vec());
        }
        if let Some(a) = &entry.audio {
            p = p.with_sample_rate(a.sample_rate.round() as u32).with_channels(u16::try_from(a.channels).unwrap_or(0));
        }
        match codec {
            CodecConfig::Pcm(c) => {
                p = p.with_pcm(if c.float {
                    crate::PcmFormat::float(c.bits, c.big_endian)
                } else {
                    crate::PcmFormat::int(c.bits, c.signed, c.big_endian)
                });
                p = p.with_sample_rate(c.sample_rate.round() as u32).with_channels(u16::try_from(c.channels).unwrap_or(0));
            }
            CodecConfig::Opus(o) => p = p.with_sample_rate(48_000).with_channels(u16::from(o.output_channels)),
            _ => {}
        }
        p
    }

    /// True when the samples use more than one sample description, so no single
    /// [`Track::codec_params`] describes them all.
    pub fn has_mixed_descriptions(&self) -> bool {
        self.samples.windows(2).any(|w| w[0].description_index != w[1].description_index)
    }
    /// Video parameters of the track's first sample description, or `None` for other track kinds.
    /// A decoder of the track takes [`Track::decoded_entry`], which can be another.
    pub fn video(&self) -> Option<&crate::isobmff::codec::VideoParams> {
        self.entries.first().and_then(|e| e.video.as_ref())
    }
    /// The color palette for the first sample entry, if present (e.g. 8-bit Cinepak with a custom color table).
    pub fn palette(&self) -> Option<[u8; 768]> {
        self.palette_for(1)
    }
    /// The color palette for the given 1-based sample description index, if present.
    pub fn palette_for(&self, description_index: u32) -> Option<[u8; 768]> {
        let i = description_index.checked_sub(1)? as usize;
        self.entries.get(i)?.palette()
    }
    /// Clockwise quarter turns (0–3) the `tkhd` matrix applies for display, or None when it is not
    /// a pure 0/90/180/270° rotation (mirrored, scaled or sheared — left to the caller).
    ///
    /// ISO/IEC 14496-12 §8.3.2: a sample point (p, q) is displayed at p′ = a·p + c·q + x,
    /// q′ = b·p + d·q + y for the matrix {a, b, u, c, d, v, x, y, w}, with y pointing down. So
    /// {0, 1, −1, 0} sends the top row to the right-hand column (90° clockwise — iPhone portrait
    /// video), {−1, 0, 0, −1} is 180° and {0, −1, 1, 0} is 270°. Only the signs matter: a·d − b·c
    /// carries the scale, which the presentation size already reflects.
    pub fn display_rotation(&self) -> Option<u8> {
        let [a, b, _, c, d, _, _, _, _] = self.matrix;
        match (a.signum(), b.signum(), c.signum(), d.signum()) {
            (1, 0, 0, 1) => Some(0),
            (0, 1, -1, 0) => Some(1),
            (-1, 0, 0, -1) => Some(2),
            (0, -1, 1, 0) => Some(3),
            _ => None,
        }
    }
    /// The first sample entry's audio parameters, or `None` for non-audio tracks. A decoder of
    /// the track takes [`Track::decoded_entry`], which can be another.
    pub fn audio(&self) -> Option<&crate::isobmff::codec::AudioParams> {
        self.entries.first().and_then(|e| e.audio.as_ref())
    }
    /// The samples the file holds: [`samples`](Self::samples) up to the last one whose bytes are
    /// all in the file, with the same indices. That is all of them, unless the file was cut short
    /// (a recording that stopped, a download that did not finish): its `moov` still lists the
    /// samples it lost, and reading one fails with [`Error::Truncated`]. Such a track plays to its
    /// end when a player takes the end of this list for the end of the track and flushes the
    /// decoder there.
    ///
    /// Only the samples after the last one in the file count as lost: one past the end of the file
    /// with a later one inside it is damage, and is in this list. Empty when the file holds no
    /// sample of the track, for example when only the headers of a file were opened.
    pub fn held_samples(&self) -> &[Sample] {
        self.samples.get(..self.held).unwrap_or(&self.samples)
    }
    /// Presentation (edit-adjusted) pts of sample `i`.
    pub fn presentation_pts(&self, i: usize) -> Option<i64> {
        self.samples.get(i).map(|s| s.pts.saturating_add(self.edit_offset))
    }
    /// Index of the sample being presented at raw media time `pts` (the last sample, in
    /// presentation order, whose pts is ≤ `pts`; the first sample if `pts` precedes all). In a
    /// file cut short this goes by the samples it holds ([`Track::held_samples`]), so a time after
    /// the cut gives the last one presented; by all samples when the file holds none.
    pub fn sample_at_pts(&self, pts: i64) -> Option<usize> {
        if self.pts_order.is_empty() {
            return None;
        }
        let k = self.pts_order.partition_point(|&i| self.samples[i as usize].pts <= pts);
        Some(self.pts_order[k.saturating_sub(1)] as usize)
    }
    /// Like [`sample_at_pts`](Self::sample_at_pts) but for edit-adjusted presentation time.
    pub fn sample_at_presentation_time(&self, t: i64) -> Option<usize> {
        self.sample_at_pts(t.saturating_sub(self.edit_offset))
    }
    /// The closest sync sample at or before `index` (decode order); 0 if there is none.
    pub fn sync_sample_before(&self, index: usize) -> usize {
        let k = self.sync_index.partition_point(|&i| i as usize <= index);
        if k == 0 { 0 } else { self.sync_index[k - 1] as usize }
    }
    /// Indices of all sync samples.
    pub fn sync_samples(&self) -> &[u32] {
        &self.sync_index
    }

    /// Builds the indexes over the samples of a file `file_len` bytes long.
    fn finish_indexes(&mut self, file_len: u64) {
        self.held = self.samples.iter().rposition(|s| s.is_in_file(file_len)).map_or(0, |i| i + 1);
        let presented = if self.held == 0 { self.samples.len() } else { self.held };
        self.sync_index = self.samples.iter().enumerate().filter(|(_, s)| s.is_sync).map(|(i, _)| i as u32).collect();
        let mut order: Vec<u32> = (0..presented as u32).collect();
        order.sort_by_key(|&i| (self.samples[i as usize].pts, i));
        self.pts_order = order;
    }
}

/// Text metadata from `udta` (QuickTime `©xxx` atoms and iTunes-style `meta/ilst`, incl. `keys`).
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Metadata {
    /// (key, value) pairs in file order. Keys are `©xxx` atom names or `keys` item names.
    pub entries: Vec<(String, String)>,
}

impl Metadata {
    /// The value of the first entry whose key equals `key`.
    pub fn get(&self, key: &str) -> Option<&str> {
        self.entries.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
    }
    /// Title from `©nam` or the `com.apple.quicktime.title` key.
    pub fn title(&self) -> Option<&str> {
        self.get("©nam").or_else(|| self.get("com.apple.quicktime.title")).or_else(|| self.get("title"))
    }
}

/// A parsed MP4/MOV file (headers and sample tables; media data stays in the source).
#[derive(Clone, Debug, PartialEq)]
pub struct Mp4File {
    /// `ftyp` major brand.
    pub major_brand: FourCc,
    /// `ftyp` minor version.
    pub minor_version: u32,
    /// `ftyp` compatible brands.
    pub compatible_brands: Vec<FourCc>,
    /// QuickTime file (major brand `qt  ` or no `ftyp`).
    pub is_quicktime: bool,
    /// Movie timescale (`mvhd`).
    pub timescale: u32,
    /// Movie duration in the movie timescale (`mvhd`; for fragmented files, at least the longest
    /// track, and for one cut short, the longest track).
    pub duration: u64,
    /// Tracks in `trak` order. The track indices taken by other methods refer to this list.
    pub tracks: Vec<Track>,
    /// Text metadata from `udta`.
    pub metadata: Metadata,
    /// File uses movie fragments (`mvex` present).
    pub fragmented: bool,
    /// Byte offset of the `moov` box.
    pub moov_offset: u64,
    /// Number of `moof` boxes read. A last `moof` that the file ends inside is not read.
    pub fragment_count: usize,
    /// Nero chapter list (`udta/chpl`), starts in the movie timescale. QuickTime chapter tracks
    /// live in media data: read them with [`Mp4File::read_chapters`].
    pub chpl_chapters: Vec<crate::isobmff::Chapter>,
}

impl Mp4File {
    /// Read the bytes of sample `index` of track `track` (index into [`tracks`](Self::tracks)).
    pub fn read_sample<S: ByteSource + ?Sized>(&self, src: &S, track: usize, index: usize) -> Result<Vec<u8>> {
        let t = self.tracks.get(track).ok_or(Error::NoSuchTrack(track))?;
        let s = t.samples.get(index).ok_or(Error::NoSuchSample(index))?;
        read_range(src, s.offset, s.size as u64)
    }
    /// Index of the sample of track `track` being presented at raw media time `pts`; see [`Track::sample_at_pts`]. `None` if `track` is out of range or has no samples.
    pub fn sample_at_pts(&self, track: usize, pts: i64) -> Option<usize> {
        self.tracks.get(track)?.sample_at_pts(pts)
    }
    /// The closest sync sample at or before `index` in track `track`, in decode order; see [`Track::sync_sample_before`]. `None` if `track` is out of range.
    pub fn sync_sample_before(&self, track: usize, index: usize) -> Option<usize> {
        Some(self.tracks.get(track)?.sync_sample_before(index))
    }
    /// The chapter list: the QuickTime chapter track (the text track an enabled track's `tref/chap`
    /// points at; titles read from `src`, starts in the movie timescale, edit-adjusted) when there is
    /// one, else the Nero `chpl` list. Empty when the file has neither.
    ///
    /// Chapters outside the track's first non-empty edit are left out, and one spanning that edit's
    /// start begins where the edit does; later edits are ignored. Titles are cut to
    /// [`MAX_CHAPTER_TITLE_BYTES`](crate::isobmff::MAX_CHAPTER_TITLE_BYTES).
    pub fn read_chapters<S: ByteSource + ?Sized>(&self, src: &S) -> Result<Vec<crate::isobmff::Chapter>> {
        let chap_id = self
            .tracks
            .iter()
            .filter(|t| t.enabled)
            .flat_map(|t| &t.references)
            .find(|(k, _)| k == b"chap")
            .and_then(|(_, ids)| ids.first().copied());
        let Some(t) = chap_id.and_then(|id| self.tracks.iter().find(|t| t.id == id)) else { return Ok(self.chpl_chapters.clone()) };
        let edit = t.edits.iter().find(|e| e.media_time != -1);
        let media_start = edit.map_or(i64::MIN, |e| e.media_time);
        let media_end = edit
            .filter(|e| e.segment_duration > 0)
            .map_or(i64::MAX, |e| media_start.saturating_add(rescale(i128::from(e.segment_duration), self.timescale, t.timescale)));
        let mut out = Vec::new();
        for s in t.samples.iter().take(crate::isobmff::MAX_CHAPTERS.saturating_mul(16)) {
            if s.pts >= media_end || (s.pts.saturating_add(i64::from(s.duration)) <= media_start && s.pts < media_start) {
                continue;
            }
            let data = read_range(src, s.offset, u64::from(s.size).min(MAX_CHAPTER_SAMPLE_BYTES))?;
            let title = if u64::from(s.size) > MAX_CHAPTER_SAMPLE_BYTES {
                crate::isobmff::chapters::parse_text_sample_prefix(&data)
            } else {
                crate::isobmff::chapters::parse_text_sample(&data)
            };
            let title = title.unwrap_or_default();
            let title = crate::isobmff::chapters::truncate_utf8(&title, crate::isobmff::MAX_CHAPTER_TITLE_BYTES).to_string();
            let pts = s.pts.max(media_start).saturating_add(t.edit_offset).max(0) as u64;
            let start = if t.timescale == 0 {
                0
            } else {
                (u128::from(pts) * u128::from(self.timescale) / u128::from(t.timescale)).min(u128::from(u64::MAX)) as u64
            };
            out.push(crate::isobmff::Chapter { start, title });
        }
        Ok(out)
    }
    /// When the movie was created (`mvhd`, read from `src`), in seconds since 1904-01-01 00:00 UTC
    /// ([`SECONDS_FROM_1904_TO_1970`] earlier than Unix time); `None` when the file leaves it 0.
    /// Some cameras store local time here. [`Mp4File::read_track_creation_time`] has the time of
    /// each track.
    pub fn read_creation_time<S: ByteSource + ?Sized>(&self, src: &S) -> Result<Option<u64>> {
        for b in boxes_at(src, self.moov_payload(src)?) {
            let (kind, payload) = b?;
            if kind == b"mvhd" {
                return Ok(read_header_start(src, payload, "mvhd")?.0);
            }
        }
        Ok(None)
    }
    /// When the media of the track with the ID `track_id` ([`Track::id`]) was created (`mdhd`, else
    /// the track's own time in `tkhd`, read from `src`), counted like
    /// [`Mp4File::read_creation_time`]. `None` when the file leaves both 0 or has no such track; the
    /// first track counts when several share the ID.
    pub fn read_track_creation_time<S: ByteSource + ?Sized>(&self, src: &S, track_id: u32) -> Result<Option<u64>> {
        for b in boxes_at(src, self.moov_payload(src)?) {
            let (kind, trak) = b?;
            if kind != b"trak" {
                continue;
            }
            let (mut created, mut id, mut mdia) = (None, 0, None);
            for b in boxes_at(src, trak) {
                let (kind, payload) = b?;
                match &kind.0 {
                    b"tkhd" => (created, id) = read_header_start(src, payload, "tkhd")?,
                    b"mdia" => mdia = Some(payload),
                    _ => {}
                }
            }
            if id != track_id {
                continue;
            }
            if let Some(mdia) = mdia {
                for b in boxes_at(src, mdia) {
                    let (kind, payload) = b?;
                    if kind == b"mdhd" {
                        created = read_header_start(src, payload, "mdhd")?.0.or(created);
                    }
                }
            }
            return Ok(created);
        }
        Ok(None)
    }
    /// Where the payload of the `moov` box is in `src`.
    fn moov_payload<S: ByteSource + ?Sized>(&self, src: &S) -> Result<Range<u64>> {
        let (moov, end) = box_at(src, self.moov_offset, src.len())?;
        if moov.kind != b"moov" {
            return Err(Error::NoMoov);
        }
        Ok(self.moov_offset + moov.header_len..end)
    }
    /// First track of the given kind.
    pub fn track_of_kind(&self, kind: TrackKind) -> Option<usize> {
        self.tracks.iter().position(|t| t.kind == kind)
    }
}

/// Most of a chapter sample read for its title: its 16-bit length and far more title than is kept.
/// A longer title is decoded from what this holds of it.
const MAX_CHAPTER_SAMPLE_BYTES: u64 = 4098;

/// Version, flags, the two 64-bit times and the 32-bit field that a version 1 `mvhd`, `tkhd` or
/// `mdhd` starts with.
const MAX_HEADER_START: u64 = 24;

/// The header of the box at `offset`, and where the box ends: at `limit` at the latest.
fn box_at<S: ByteSource + ?Sized>(src: &S, offset: u64, limit: u64) -> Result<(BoxHeader, u64)> {
    let mut buf = [0u8; BoxHeader::MAX_LEN];
    let n = limit.saturating_sub(offset).min(buf.len() as u64) as usize;
    src.read_at(offset, &mut buf[..n])?;
    let h = BoxHeader::parse(&buf[..n])?;
    Ok((h, h.size.map_or(limit, |size| offset.saturating_add(size).min(limit))))
}

/// The kind and payload range of each box in the range `within` of `src`; only box headers are read.
fn boxes_at<S: ByteSource + ?Sized>(src: &S, within: Range<u64>) -> impl Iterator<Item = Result<(FourCc, Range<u64>)>> {
    let Range { start: mut offset, end } = within;
    std::iter::from_fn(move || {
        if end.saturating_sub(offset) < 8 {
            return None;
        }
        let found = box_at(src, offset, end).map(|(b, next)| (b.kind, offset + b.header_len..next));
        offset = found.as_ref().map_or(end, |(_, payload)| payload.end);
        Some(found)
    })
}

/// The creation time (`None` for 0) in the `mvhd`, `tkhd` or `mdhd` with this payload, and the 32-bit
/// field after its two times: the track ID in `tkhd`, the timescale in the others. The times have 64
/// bits in version 1 and 32 bits otherwise.
fn read_header_start<S: ByteSource + ?Sized>(src: &S, payload: Range<u64>, name: &'static str) -> Result<(Option<u64>, u32)> {
    let start = read_range(src, payload.start, (payload.end - payload.start).min(MAX_HEADER_START))?;
    let mut c = Cur::labeled(&start, name);
    let (version, _) = c.full_header()?;
    let created = if version == 1 { c.u64()? } else { u64::from(c.u32()?) };
    c.skip(if version == 1 { 8 } else { 4 })?;
    Ok(((created != 0).then_some(created), c.u32()?))
}

fn read_range<S: ByteSource + ?Sized>(src: &S, offset: u64, size: u64) -> Result<Vec<u8>> {
    let end = offset.checked_add(size).ok_or(Error::Truncated("sample"))?;
    if end > src.len() {
        return Err(Error::Truncated("sample data"));
    }
    let mut v = vec![0u8; size as usize];
    src.read_at(offset, &mut v)?;
    Ok(v)
}

/// Parse an MP4/MOV file. Only box headers, `ftyp`, `moov` and `moof` boxes, and a four-byte
/// trailer after the last box, are read. Four zero bytes there are the QuickTime terminator; any
/// other trailer shorter than a box header is a header the file was cut inside, so the file counts
/// as cut short.
pub fn open<S: ByteSource>(src: S) -> Result<Mp4File> {
    let len = src.len();
    let mut offset = 0u64;
    let mut ftyp: Option<Vec<u8>> = None;
    let mut moov: Option<(u64, Vec<u8>)> = None;
    let mut moofs: Vec<(u64, Vec<u8>)> = Vec::new();
    // The file ends inside a box or a box header, or lacks media data of its last fragment.
    let mut cut_short = false;
    while offset + 8 <= len {
        let n = (len - offset).min(32) as usize;
        let mut hb = [0u8; 32];
        src.read_at(offset, &mut hb[..n])?;
        let h = match BoxHeader::parse(&hb[..n]) {
            Ok(h) => h,
            // The file ends inside the header (a 64-bit size or a `uuid` type): it was cut here.
            Err(Error::Truncated(_)) => {
                cut_short = true;
                break;
            }
            Err(e) => return Err(e),
        };
        let size = h.size.unwrap_or(len - offset);
        let end = offset.saturating_add(size).min(len);
        let cut = end - offset < size;
        cut_short |= cut;
        let body_len = end.saturating_sub(offset + h.header_len);
        let read_body = |max: u64| -> Result<Vec<u8>> {
            if body_len > max {
                return Err(Error::TooLarge("header box"));
            }
            read_range(&src, offset + h.header_len, body_len)
        };
        match &h.kind.0 {
            b"ftyp" if ftyp.is_none() => ftyp = Some(read_body(1 << 16)?),
            b"moov" if moov.is_none() => moov = Some((offset, read_body(MAX_HEADER_BOX)?)),
            // A `moof` the file ends inside is left out: the media data its runs point to follows
            // it, so none of its samples is in the file.
            b"moof" if !cut => moofs.push((offset, read_body(MAX_HEADER_BOX)?)),
            _ => {}
        }
        if h.size.is_none() {
            break;
        }
        // A box that claims to run past the end of the file ends the scan.
        offset = end;
    }
    // Fewer bytes after the last box than a box header holds: the file ends inside that header,
    // unless they are the QuickTime terminator.
    if !cut_short && offset < len && len - offset < 8 {
        // A complete QuickTime terminator is four zero bytes. Other short trailers are partial headers.
        let mut terminator = [0; 4];
        cut_short = len - offset != 4 || src.read_at(offset, &mut terminator).is_err() || terminator != [0; 4];
    }
    let (moov_offset, moov) = moov.ok_or(Error::NoMoov)?;
    let mut file = Mp4File {
        major_brand: FourCc::default(),
        minor_version: 0,
        compatible_brands: Vec::new(),
        is_quicktime: true,
        timescale: 0,
        duration: 0,
        tracks: Vec::new(),
        metadata: Metadata::default(),
        fragmented: false,
        moov_offset,
        fragment_count: moofs.len(),
        chpl_chapters: Vec::new(),
    };
    if let Some(f) = &ftyp {
        let mut c = Cur::labeled(f, "ftyp");
        file.major_brand = c.fourcc()?;
        file.minor_version = c.u32().unwrap_or(0);
        while c.remaining() >= 4 {
            file.compatible_brands.push(c.fourcc()?);
        }
        file.is_quicktime = file.major_brand == b"qt  ";
    }
    let mut trex: HashMap<u32, Trex> = HashMap::new();
    let mut trak_payloads = Vec::new();
    let mut meta_left = MAX_METADATA_BYTES;
    let mut chpl = None;
    for b in boxes(&moov) {
        let b = b?;
        match &b.kind.0 {
            b"cmov" => return Err(Error::Unsupported("compressed movie header (cmov)".into())),
            b"mvhd" => {
                let mut c = Cur::labeled(b.payload, "mvhd");
                let (v, _) = c.full_header()?;
                if v == 1 {
                    c.skip(16)?;
                    file.timescale = c.u32()?;
                    file.duration = c.u64()?;
                } else {
                    c.skip(8)?;
                    file.timescale = c.u32()?;
                    file.duration = c.u32()? as u64;
                }
            }
            b"trak" => trak_payloads.push(b.payload),
            b"mvex" => {
                file.fragmented = true;
                for m in boxes(b.payload).map_while(|b| b.ok()) {
                    if m.kind == b"trex" {
                        let mut c = Cur::labeled(m.payload, "trex");
                        c.full_header()?;
                        let id = c.u32()?;
                        trex.insert(id, Trex { description_index: c.u32()?, duration: c.u32()?, size: c.u32()?, flags: c.u32()? });
                    }
                }
            }
            b"udta" => {
                parse_udta(b.payload, &mut file.metadata, &mut meta_left);
                chpl = find(b.payload, b"chpl");
            }
            b"meta" => parse_meta(b.payload, &mut file.metadata, &mut meta_left),
            _ => {}
        }
    }
    if let Some(p) = chpl {
        file.chpl_chapters = crate::isobmff::chapters::parse_chpl(p, file.timescale);
    }
    let mut budget = SampleBudget::new(len);
    for p in trak_payloads {
        let t = parse_trak(p, &file, len, &mut budget, &mut meta_left)?;
        file.tracks.push(t);
    }
    // Movie fragments.
    let mut next_dts: Vec<i64> =
        file.tracks.iter().map(|t| t.samples.last().map(|s| s.dts.saturating_add(i64::from(s.duration))).unwrap_or(0)).collect();
    // A duplicate track ID resolves to its first track.
    let mut track_index = HashMap::new();
    for (i, t) in file.tracks.iter().enumerate() {
        track_index.entry(t.id).or_insert(i);
    }
    let mut before_last_moof = Vec::new();
    for (i, (moof_off, moof)) in moofs.iter().enumerate() {
        if i + 1 == moofs.len() {
            before_last_moof = file.tracks.iter().map(|t| t.samples.len()).collect();
        }
        let moof = Moof { offset: *moof_off, body: moof, file_end: (i + 1 == moofs.len()).then_some(len) };
        // Samples of the last `moof` left out because their bytes are not in the file: a cut.
        cut_short |= parse_moof(moof, &mut file.tracks, &track_index, &trex, &mut next_dts, &mut budget)?;
    }
    // A file cut inside the media data of its last fragment still lists the samples of that
    // fragment whose bytes it lost. Each track ends at its last sample there that the file holds.
    for (t, from) in file.tracks.iter_mut().zip(before_last_moof) {
        let keep = t.samples.get(from..).and_then(|run| run.iter().rposition(|s| s.is_in_file(len))).map_or(from, |i| from + i + 1);
        cut_short |= keep < t.samples.len();
        t.samples.truncate(keep);
    }
    // The durations `moov` declares for a fragmented file may cover fragments a cut lost: a file
    // cut short lasts as long as the samples it holds are shown.
    let held_only = file.fragmented && cut_short;
    if held_only {
        file.duration = 0;
    }
    for t in &mut file.tracks {
        if held_only || (file.fragmented && !moofs.is_empty()) {
            let d: u64 = t.samples.iter().map(|s| s.duration as u64).sum();
            t.duration = if held_only { d.max(shown_until(&t.samples)) } else { t.duration.max(d) };
            if t.timescale > 0 && file.timescale > 0 {
                let md = (t.duration as u128 * file.timescale as u128 / t.timescale as u128) as u64;
                file.duration = file.duration.max(md);
            }
        }
        t.finish_indexes(len);
        // Timecode start frame from the first sample.
        if let Some(CodecConfig::Timecode(tc)) = t.entries.first_mut().map(|e| &mut e.codec)
            && let Some(s) = t.samples.first()
            && s.size >= 4
        {
            let mut b = [0u8; 4];
            if src.read_at(s.offset, &mut b).is_ok() {
                tc.start_frame = Some(u32::from_be_bytes(b));
            }
        }
        t.mpeg_audio = mpeg_audio_layers(t, &src);
    }
    Ok(file)
}

/// How long `samples`, in decode order, run: from the decode time of the first to where the last
/// of them stops being shown. A cut that loses B-frames can hold a picture shown after them, past
/// the sum of the durations.
fn shown_until(samples: &[Sample]) -> u64 {
    let Some(first) = samples.first() else { return 0 };
    let end = samples.iter().map(|s| i128::from(s.pts) + i128::from(s.duration)).max().unwrap_or_default();
    u64::try_from((end - i128::from(first.dts)).max(0)).unwrap_or(u64::MAX)
}

/// For each [`CodecConfig::Mp3`] entry, the layer its first sample's frame header names (these
/// entries name none: ffmpeg stores MP2 as `mp4a` + 0x6B), else what the sample entry says
/// (QuickTime `.mp2`, `.mp3`).
fn mpeg_audio_layers<S: ByteSource>(t: &Track, src: &S) -> Vec<Option<crate::CodecId>> {
    use crate::CodecId;
    let from_header = |index: u32| {
        let s = t.samples.iter().find(|s| s.description_index == index && s.size >= 4)?;
        let mut b = [0u8; 4];
        src.read_at(s.offset, &mut b).ok()?;
        if b[0] != 0xFF || b[1] & 0xE0 != 0xE0 {
            return None;
        }
        match (b[1] >> 1) & 3 {
            3 => Some(CodecId::Mp1),
            2 => Some(CodecId::Mp2),
            1 => Some(CodecId::Mp3),
            _ => None,
        }
    };
    (1..)
        .zip(&t.entries)
        .map(|(index, e)| match e.codec {
            CodecConfig::Mp3 => from_header(index).or(Some(if e.format == b".mp2" { CodecId::Mp2 } else { CodecId::Mp3 })),
            _ => None,
        })
        .collect()
}

#[derive(Clone, Copy, Debug, Default)]
struct Trex {
    description_index: u32,
    duration: u32,
    size: u32,
    flags: u32,
}

fn parse_language(code: u16) -> String {
    if code < 0x400 {
        // QuickTime Macintosh language code.
        return if code == 0 { "eng".into() } else { "und".into() };
    }
    let c = |s: u16| (((code >> s) & 0x1F) as u8 + 0x60) as char;
    let s: String = [c(10), c(5), c(0)].into_iter().collect();
    if s.chars().all(|ch| ch.is_ascii_lowercase()) { s } else { "und".into() }
}

fn rescale(v: i128, from: u32, to: u32) -> i64 {
    if from == 0 {
        return 0;
    }
    (v * to as i128 / from as i128).clamp(i64::MIN as i128, i64::MAX as i128) as i64
}

/// Length of a title's decoded text without building it, so the metadata budget can be
/// charged before any conversion allocates: the exact `from_utf8_lossy` length for plain
/// text (see [`metadata::lossy_len`]), and for UTF-16BE the sum of the decoded chars'
/// lengths (an unpaired unit counts as the three-byte replacement char, as decoding does).
fn title_text_len(s: &[u8]) -> usize {
    match s.strip_prefix(&[0xFE, 0xFF]) {
        Some(rest) => char::decode_utf16(rest.as_chunks::<2>().0.iter().map(|bytes| u16::from_be_bytes(*bytes)))
            .map(|r| r.unwrap_or(char::REPLACEMENT_CHARACTER).len_utf8())
            .sum(),
        None => metadata::lossy_len(s),
    }
}

/// Decode a track-title text: UTF-16BE when it carries the FE FF BOM, plain UTF-8 lossy
/// otherwise (the same reading the structured-string atoms elsewhere in this crate get).
/// The decoded length is charged against the metadata budget before the text is built,
/// like the `©xxx` and `ilst` paths: a hostile title cannot force an allocation far past
/// the cap (each invalid UTF-8 byte would otherwise become a three-byte replacement).
/// An empty text is absent and charges nothing.
fn decode_title_text(s: &[u8], left: &mut usize) -> Option<String> {
    let len = title_text_len(s);
    if len == 0 || !metadata::charge_metadata(left, 0, len) {
        return None;
    }
    Some(match s.strip_prefix(&[0xFE, 0xFF]) {
        Some(rest) => char::decode_utf16(rest.as_chunks::<2>().0.iter().map(|bytes| u16::from_be_bytes(*bytes)))
            .map(|r| r.unwrap_or(char::REPLACEMENT_CHARACTER))
            .collect(),
        None => String::from_utf8_lossy(s).into_owned(),
    })
}

/// A `trak/udta/name` title, charged against the metadata budget like other text metadata.
/// Two shapes exist: the plain bytes ffmpeg writes (no header, optionally NUL-terminated)
/// and the QuickTime string-atom form `[u16 length][u16 locale][text]` used for `©nam`
/// and timecode names elsewhere in this crate.
fn track_title(payload: &[u8], left: &mut usize) -> Option<String> {
    if payload.len() >= 4 {
        let n = u16::from_be_bytes([payload[0], payload[1]]) as usize;
        // A complete QuickTime string atom fills the payload exactly ([len][locale][text]).
        // A plain payload whose first two bytes coincidentally encode a fitting length is
        // longer than that, and stays plain: reading it as structured would drop its head
        // (the four header bytes) and its tail (everything past byte 4+n).
        match payload.get(4..4 + n) {
            Some(s) if n > 0 && payload.len() == 4 + n => decode_title_text(s, left),
            _ => decode_title_text(plain_title_bytes(payload), left),
        }
    } else {
        decode_title_text(plain_title_bytes(payload), left)
    }
}

/// The text bytes of a plain (unstructured) title payload, up to its terminator. UTF-16BE
/// text (FE FF BOM) terminates on an aligned U+0000 unit: splitting at the first zero byte
/// would cut every ASCII-range character in half and drop the title behind its BOM.
fn plain_title_bytes(payload: &[u8]) -> &[u8] {
    if payload.starts_with(&[0xFE, 0xFF]) {
        let mut i = 2;
        while i + 1 < payload.len() {
            if payload[i] == 0 && payload[i + 1] == 0 {
                return &payload[..i];
            }
            i += 2;
        }
        payload
    } else {
        payload.split(|&b| b == 0).next().unwrap_or(&[])
    }
}

/// A 3GP title atom (`tnam`/`titl`, as current ffmpeg writes track titles):
/// version/flags + language + NUL-terminated text.
fn track_title_3gp(payload: &[u8], left: &mut usize) -> Option<String> {
    decode_title_text(plain_title_bytes(payload.get(6..)?), left)
}

fn parse_trak(p: &[u8], file: &Mp4File, file_len: u64, budget: &mut SampleBudget, meta_left: &mut usize) -> Result<Track> {
    let mut t = Track {
        id: 0,
        kind: TrackKind::Other,
        handler: FourCc::default(),
        handler_name: String::new(),
        name: None,
        timescale: 0,
        duration: 0,
        tkhd_duration: 0,
        language: "und".into(),
        width: 0,
        height: 0,
        enabled: true,
        alternate_group: 0,
        volume: 0,
        matrix: [0x10000, 0, 0, 0, 0x10000, 0, 0, 0, 0x4000_0000],
        entries: Vec::new(),
        samples: Vec::new(),
        edits: Vec::new(),
        edit_offset: 0,
        references: Vec::new(),
        sdtp: Vec::new(),
        sample_groups: Vec::new(),
        pcm_chunked: false,
        held: 0,
        sync_index: Vec::new(),
        pts_order: Vec::new(),
        mpeg_audio: Vec::new(),
    };
    let mut mdia = None;
    for b in boxes(p) {
        let b = b?;
        match &b.kind.0 {
            b"tkhd" => {
                let mut c = Cur::labeled(b.payload, "tkhd");
                let (v, flags) = c.full_header()?;
                t.enabled = flags & 1 != 0;
                if v == 1 {
                    c.skip(16)?;
                    t.id = c.u32()?;
                    c.skip(4)?;
                    t.tkhd_duration = c.u64()?;
                } else {
                    c.skip(8)?;
                    t.id = c.u32()?;
                    c.skip(4)?;
                    t.tkhd_duration = c.u32()? as u64;
                }
                c.skip(8)?;
                let _layer = c.i16()?;
                t.alternate_group = c.u16()?;
                t.volume = c.i16()?;
                c.skip(2)?;
                for m in t.matrix.iter_mut() {
                    *m = c.i32()?;
                }
                t.width = c.u32()? >> 16;
                t.height = c.u32()? >> 16;
            }
            b"edts" => {
                if let Some(e) = find(b.payload, b"elst") {
                    let mut c = Cur::labeled(e, "elst");
                    let (v, _) = c.full_header()?;
                    let n = c.count(if v == 1 { 20 } else { 12 })?;
                    for _ in 0..n {
                        let (segment_duration, media_time) = if v == 1 { (c.u64()?, c.i64()?) } else { (c.u32()? as u64, c.i32()? as i64) };
                        t.edits.push(Edit { segment_duration, media_time, media_rate: c.i32()? });
                    }
                }
            }
            b"tref" => {
                for r in boxes(b.payload).map_while(|b| b.ok()) {
                    let ids = r.payload.as_chunks::<4>().0.iter().map(|c| u32::from_be_bytes([c[0], c[1], c[2], c[3]])).collect();
                    t.references.push((r.kind, ids));
                }
            }
            b"udta" if t.name.is_none() => {
                t.name = find(b.payload, b"name")
                    .and_then(|p| track_title(p, meta_left))
                    .or_else(|| find(b.payload, b"tnam").or_else(|| find(b.payload, b"titl")).and_then(|p| track_title_3gp(p, meta_left)));
            }
            b"mdia" => mdia = Some(b.payload),
            _ => {}
        }
    }
    let mdia = mdia.ok_or_else(|| Error::Invalid("trak without mdia".into()))?;
    let mut minf = None;
    for b in boxes(mdia) {
        let b = b?;
        match &b.kind.0 {
            b"mdhd" => {
                let mut c = Cur::labeled(b.payload, "mdhd");
                let (v, _) = c.full_header()?;
                if v == 1 {
                    c.skip(16)?;
                    t.timescale = c.u32()?;
                    t.duration = c.u64()?;
                } else {
                    c.skip(8)?;
                    t.timescale = c.u32()?;
                    t.duration = c.u32()? as u64;
                }
                t.language = parse_language(c.u16()?);
            }
            b"hdlr" => {
                let mut c = Cur::labeled(b.payload, "hdlr");
                c.full_header()?;
                let _pre = c.u32()?;
                t.handler = c.fourcc()?;
                c.skip(12)?;
                let name = c.rest();
                // ISO: null-terminated UTF-8; QuickTime: Pascal string.
                let s = if !name.is_empty() && name[0] as usize == name.len() - 1 && name.len() > 1 {
                    &name[1..]
                } else {
                    name.split(|&b| b == 0).next().unwrap_or(&[])
                };
                t.handler_name = String::from_utf8_lossy(s).into_owned();
            }
            b"minf" => minf = Some(b.payload),
            _ => {}
        }
    }
    t.kind = match &t.handler.0 {
        b"vide" => TrackKind::Video,
        b"soun" => TrackKind::Audio,
        b"tmcd" => TrackKind::Timecode,
        b"text" | b"sbtl" | b"subt" | b"clcp" => TrackKind::Subtitle,
        _ => TrackKind::Other,
    };
    // Edit offset in media timescale.
    let mut empty = 0i128;
    for e in &t.edits {
        if e.media_time == -1 {
            empty += e.segment_duration as i128;
        } else {
            t.edit_offset = rescale(empty, file.timescale, t.timescale).saturating_sub(e.media_time);
            break;
        }
    }
    if let Some(stbl) = minf.and_then(|m| find(m, b"stbl")) {
        parse_stbl(stbl, &mut t, file.is_quicktime, file_len, budget)?;
    }
    Ok(t)
}

mod metadata;
mod moof;
mod stbl;

use metadata::{parse_meta, parse_udta};
use moof::{Moof, parse_moof};
use stbl::parse_stbl;

#[cfg(test)]
mod track_title_tests {
    use super::{Track, open, track_title, track_title_3gp};
    use crate::isobmff::{Brand, Mp4Writer, SampleEntry, TrackConfig, WriteSample, WriterOptions};
    use std::io::Cursor;

    #[test]
    fn plain_and_structured_titles_decode() {
        let mut left = 1 << 20;
        // ffmpeg's plain form, with and without the terminating NUL
        assert_eq!(track_title(b"Game", &mut left).as_deref(), Some("Game"));
        assert_eq!(track_title(b"Game\0ignored", &mut left).as_deref(), Some("Game"));
        // QuickTime string atom: [u16 length][u16 locale][text]
        assert_eq!(track_title(b"\x00\x04\x55\xc4Game", &mut left).as_deref(), Some("Game"));
        // structured form with UTF-16BE text behind a BOM
        let mut utf16 = vec![0x00, 0x0A, 0x00, 0x00, 0xFE, 0xFF];
        utf16.extend("Game".encode_utf16().flat_map(|u| u.to_be_bytes()));
        assert_eq!(track_title(&utf16, &mut left).as_deref(), Some("Game"));
        // plain UTF-16BE behind a BOM, U+0000-terminated: the terminator is an aligned
        // zero unit, not the high byte of every ASCII-range character
        let mut plain16 = vec![0xFE, 0xFF];
        plain16.extend("Game".encode_utf16().flat_map(|u| u.to_be_bytes()));
        plain16.extend_from_slice(&[0x00, 0x00]);
        plain16.extend_from_slice(b"ignored");
        assert_eq!(track_title(&plain16, &mut left).as_deref(), Some("Game"));
        // a long plain title from another muxer: its first two bytes ('AA' = 0x4141) happen
        // to encode a fitting length, but the payload is longer than the claimed atom, so
        // it stays plain and round-trips whole instead of losing head and tail
        let long_plain = vec![b'A'; 18_000];
        let mut big_left = 1 << 20;
        assert_eq!(track_title(&long_plain, &mut big_left).map(|t| t.len()), Some(18_000));
        // empty stays absent, and an exhausted budget refuses the title
        assert_eq!(track_title(b"", &mut left), None);
        assert_eq!(track_title(b"\0", &mut left), None);
        assert_eq!(track_title(b"Game", &mut 0), None);
    }

    #[test]
    fn budget_is_charged_at_the_decoded_length_before_converting() {
        // Ten invalid bytes decode to ten three-byte replacements (30 bytes), so with the
        // 64-byte entry cost a budget of 93 refuses the title though the raw payload plus
        // the cost would fit, and the refusal leaves the budget untouched.
        let payload = [0xFFu8; 10];
        let mut left = 93;
        assert_eq!(track_title(&payload, &mut left), None);
        assert_eq!(left, 93);
        let mut left = 94;
        let text = track_title(&payload, &mut left).expect("title fits its decoded length");
        assert_eq!(text.chars().count(), 10);
        assert!(text.chars().all(|c| c == char::REPLACEMENT_CHARACTER));
        assert_eq!(left, 0);
        // an exhausted budget refuses a 3GP title the same way, before converting it
        let mut gp = vec![0x00, 0x00, 0x00, 0x00, 0x55, 0xC4];
        gp.extend_from_slice(&[0xFF; 10]);
        assert_eq!(track_title_3gp(&gp, &mut 93), None);
    }

    #[test]
    fn three_gp_titles_decode() {
        let mut left = 1 << 20;
        let mut payload = vec![0x00, 0x00, 0x00, 0x00, 0x55, 0xC4];
        payload.extend_from_slice(b"Mic\0rest");
        assert_eq!(track_title_3gp(&payload, &mut left).as_deref(), Some("Mic"));
        // UTF-16BE text after the 6-byte header, U+0000-terminated
        let mut payload16 = vec![0x00, 0x00, 0x00, 0x00, 0x55, 0xC4, 0xFE, 0xFF];
        payload16.extend("Mic".encode_utf16().flat_map(|u| u.to_be_bytes()));
        payload16.extend_from_slice(&[0x00, 0x00]);
        assert_eq!(track_title_3gp(&payload16, &mut left).as_deref(), Some("Mic"));
        assert_eq!(track_title_3gp(&payload[..5], &mut left), None);
    }

    /// A [`Track`] is still built from the fields it had before creation times were read: a new
    /// field stops this from compiling. The private ones keep this test inside the module.
    #[test]
    fn a_track_can_be_built_field_by_field() {
        let mut w = Mp4Writer::new(Cursor::new(Vec::new()), WriterOptions::new(Brand::Mp4)).unwrap();
        w.set_creation_time(Some(1));
        let i = w.add_track(TrackConfig::new(SampleEntry::jpeg(64, 48), 1000)).unwrap();
        w.write_sample(i, WriteSample { data: &[1; 8], duration: 40, composition_offset: 0, is_sync: true }).unwrap();
        let data = w.finish().unwrap().into_inner();
        let len = data.len() as u64;
        let f = open(data).unwrap();
        let t = &f.tracks[0];
        let mut built = Track {
            id: t.id,
            kind: t.kind,
            handler: t.handler,
            handler_name: t.handler_name.clone(),
            name: t.name.clone(),
            timescale: t.timescale,
            duration: t.duration,
            tkhd_duration: t.tkhd_duration,
            language: t.language.clone(),
            width: t.width,
            height: t.height,
            enabled: t.enabled,
            alternate_group: t.alternate_group,
            volume: t.volume,
            matrix: t.matrix,
            entries: t.entries.clone(),
            samples: t.samples.clone(),
            edits: t.edits.clone(),
            edit_offset: t.edit_offset,
            references: t.references.clone(),
            sdtp: t.sdtp.clone(),
            sample_groups: t.sample_groups.clone(),
            pcm_chunked: t.pcm_chunked,
            held: 0,
            sync_index: Vec::new(),
            pts_order: Vec::new(),
            mpeg_audio: t.mpeg_audio.clone(),
        };
        built.finish_indexes(len);
        assert_eq!(&built, t);
    }
}
