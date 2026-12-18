//! Muxers: progressive MP4/MOV ([`Mp4Writer`], optional faststart) and fragmented MP4 ([`FragmentedWriter`]).

use crate::isobmff::bytes::BoxBuf;
use crate::isobmff::chapters::{Chapter, normalize_chapters, text_sample, text_sample_entry_payload, write_chpl};
use crate::isobmff::codec::{CodecConfig, SampleEntry, TimecodeConfig};
use crate::isobmff::demux::Edit;
use crate::isobmff::error::{Error, Result};
use std::io::{Read, Seek, SeekFrom, Write};

/// Output flavor: determines brands and some sample-entry encodings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Brand {
    /// ISO MP4: `isom` major brand, compatible `isom iso2 avc1 mp41 mp42`.
    Mp4,
    /// QuickTime MOV: `qt  ` major brand.
    Mov,
}

/// Movie-level writer options.
#[derive(Clone, Debug)]
pub struct WriterOptions {
    /// File type brand written to `ftyp`.
    pub brand: Brand,
    /// Movie timescale (`mvhd`); default 1000.
    pub movie_timescale: u32,
    /// Text metadata written to `moov/udta` (keys like `©nam`, `©ART`, `©cmt`, `©too`).
    pub metadata: Vec<(String, String)>,
    /// Chapter marks (starts in `movie_timescale`). [`Mp4Writer`] writes them both as a QuickTime
    /// chapter track (`tref/chap` → disabled text track) and as a Nero `udta/chpl` list;
    /// [`FragmentedWriter`] writes only `chpl`. See [`crate::isobmff::chapters`] for the formats and limits.
    pub chapters: Vec<Chapter>,
    /// Additional compatible brands appended to the `ftyp` box (for example `*b"av01"`).
    pub compatible_brands: Vec<[u8; 4]>,
}

impl WriterOptions {
    /// Options for `brand` with a 1000 ticks-per-second movie timescale and no metadata.
    pub fn new(brand: Brand) -> Self {
        WriterOptions { brand, movie_timescale: 1000, metadata: Vec::new(), chapters: Vec::new(), compatible_brands: Vec::new() }
    }
}

/// Per-track configuration.
#[derive(Clone, Debug)]
pub struct TrackConfig {
    /// Sample entry (codec configuration) for the track's `stsd` box.
    pub entry: SampleEntry,
    /// Media timescale. For PCM it must equal the sample rate (one tick per audio frame).
    pub timescale: u32,
    /// ISO 639-2/T language (`und` by default).
    pub language: String,
    /// Explicit edit list (segment durations in the movie timescale). Takes precedence over `media_start`.
    pub edits: Vec<Edit>,
    /// Convenience: create one edit starting at this media time (e.g. AAC encoder delay / priming,
    /// or the first pts of a B-frame stream) spanning the rest of the media.
    pub media_start: Option<i64>,
    /// `hdlr` name; a sensible default is used when `None`.
    pub handler_name: Option<String>,
    /// Track title written to `trak/udta/name` (the stream `title` ffmpeg/OBS write), when
    /// set; read back as the demuxed track's `name`. Control characters are dropped when
    /// writing, and the title is truncated to 255 bytes on a char boundary so the plain
    /// written form cannot be misread as a length-prefixed one on the way back in.
    pub name: Option<String>,
    /// Audio pre-roll: puts every sample in a `roll` sample group (`sgpd` + `sbgp`, ISO/IEC
    /// 14496-12 §10.1) with this roll distance, the number of samples a decoder must decode before
    /// (negative) a sample for its output to be correct; -1 for AAC. Apple's decoders take an AAC
    /// track's priming from the edit list only when the track has this group. Written by
    /// [`Mp4Writer`]; [`FragmentedWriter`] ignores it.
    pub roll_distance: Option<i16>,
}

impl TrackConfig {
    /// Configuration for `entry` and a media `timescale` in ticks per second, with language `und`, no edits and no handler name.
    pub fn new(entry: SampleEntry, timescale: u32) -> Self {
        TrackConfig {
            entry,
            timescale,
            language: "und".into(),
            edits: Vec::new(),
            media_start: None,
            handler_name: None,
            name: None,
            roll_distance: None,
        }
    }
}

/// A sample handed to the muxers.
#[derive(Clone, Copy, Debug)]
pub struct WriteSample<'a> {
    /// Encoded sample payload, in the format the track's sample entry declares.
    pub data: &'a [u8],
    /// Duration in the media timescale. Ignored for PCM (each frame lasts one tick).
    pub duration: u32,
    /// pts − dts in the media timescale.
    pub composition_offset: i32,
    /// True for a sync sample (random access point, such as a key frame).
    pub is_sync: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Handler {
    Video,
    Audio,
    Timecode,
    /// QuickTime text track carrying chapter titles. Written only by the progressive writer
    /// itself, always disabled; caller-supplied tracks never get this handler.
    Text,
    /// 3GPP timed-text (`tx3g`) subtitle track: samples are handed to the writer already encoded,
    /// either one by one in decode order (durations carry the cue timing, empty samples the gaps)
    /// or whole with their starts (`add_subtitle_track`, gaps filled at finish).
    Subtitle,
    Other,
}

fn handler_of(e: &SampleEntry) -> Handler {
    if matches!(e.codec, CodecConfig::Timecode(_)) {
        Handler::Timecode
    } else if e.video.is_some() {
        Handler::Video
    } else if e.audio.is_some() {
        Handler::Audio
    } else if e.format == b"tx3g" {
        // `tx3g` reads back as `CodecConfig::Unknown` with its raw payload, so the sample entry
        // type is what names it a subtitle track, as it does for a demuxed entry being remuxed.
        Handler::Subtitle
    } else {
        Handler::Other
    }
}

/// The `CodecConfig` variant, and the fourcc of variants that cover several codecs.
fn same_codec(a: &CodecConfig, b: &CodecConfig) -> bool {
    use CodecConfig::*;
    match (a, b) {
        (ProRes { fourcc: x }, ProRes { fourcc: y })
        | (Jpeg { fourcc: x }, Jpeg { fourcc: y })
        | (Dnx { fourcc: x }, Dnx { fourcc: y })
        | (Unknown { fourcc: x, .. }, Unknown { fourcc: y, .. }) => x == y,
        _ => std::mem::discriminant(a) == std::mem::discriminant(b),
    }
}

/// Accumulated sample tables for one track.
#[derive(Clone, Debug, Default)]
struct Tables {
    stts: Vec<(u32, u32)>,
    ctts: Vec<(u32, i32)>,
    sizes: Vec<u32>,
    /// Constant sample size (PCM) — then `sizes` is unused.
    const_size: Option<u32>,
    sample_count: u64,
    /// 1-based sync sample numbers.
    sync: Vec<u32>,
    all_sync: bool,
    /// (offset relative to file start before shifting, sample count)
    chunks: Vec<(u64, u32)>,
    media_duration: u64,
    /// End of the last sample on the composition timeline (decode time + composition offset +
    /// duration, maximum over samples).
    comp_end: u64,
}

impl Tables {
    fn new() -> Self {
        Tables { all_sync: true, ..Default::default() }
    }
    fn push_run<T: PartialEq + Copy>(runs: &mut Vec<(u32, T)>, mut count: u64, v: T) {
        if let Some(last) = runs.last_mut()
            && last.1 == v
        {
            let n = count.min(u64::from(u32::MAX - last.0));
            last.0 += n as u32;
            count -= n;
        }
        while count > 0 {
            let n = count.min(u64::from(u32::MAX));
            runs.push((n as u32, v));
            count -= n;
        }
    }

    /// Records `count` samples written at `offset`, `sample_bytes` each, extending the last
    /// chunk when the write follows it. A chunk holds at most `max` samples.
    fn push_chunks(&mut self, mut offset: u64, mut count: u64, sample_bytes: u64, contiguous: bool, max: u32) {
        if contiguous && let Some(c) = self.chunks.last_mut() {
            let n = count.min(u64::from(max.saturating_sub(c.1)));
            c.1 += n as u32;
            count -= n;
            offset += n * sample_bytes;
        }
        while count > 0 {
            let n = count.min(u64::from(max));
            self.chunks.push((offset, n as u32));
            count -= n;
            offset += n * sample_bytes;
        }
    }
}

/// `stsz` counts samples (PCM: frames) in 32 bits.
fn too_many_samples() -> Error {
    Error::Mux("more than 2^32 - 1 samples in one track".into())
}

/// PCM chunk size limit, ffmpeg's: readers that take each PCM chunk as one sample (this crate's
/// demuxer among them) get samples of bounded size.
const PCM_CHUNK_BYTES: u64 = 1 << 20;

/// Byte length of one automatic-subtitle sample as the `u32` the sample table holds, checked
/// before the writer writes (or mutates any table for) the sample: a subtitle sample at or past
/// 2^32 bytes cannot be represented and is an error, never a silently truncated size.
fn subtitle_sample_size(byte_len: u64) -> Result<u32> {
    u32::try_from(byte_len).map_err(|_| Error::Mux("subtitle sample is longer than 2^32 bytes".into()))
}

/// Frames per PCM chunk: at most [`PCM_CHUNK_BYTES`], at least one frame.
fn pcm_chunk_frames(frame_bytes: u32) -> u32 {
    (PCM_CHUNK_BYTES / u64::from(frame_bytes.max(1))).max(1) as u32
}

struct WTrack {
    cfg: TrackConfig,
    id: u32,
    handler: Handler,
    pcm_frame_bytes: Option<u32>,
    t: Tables,
    /// Track id of a linked timecode track (`tref/tmcd`).
    tmcd_ref: Option<u32>,
    /// For timecode tracks: (video track index, start frame).
    tmcd_source: Option<(usize, u32)>,
    /// Track id of the chapter text track (`tref/chap`).
    chap_ref: Option<u32>,
    /// The `tkhd` enabled flag: stated internally (not on [`TrackConfig`], whose struct
    /// literals existing callers write) — set from `SubtitleOptions` for subtitle tracks and
    /// by [`Mp4Writer::set_track_enabled`]; `true` unless told otherwise, and always `false`
    /// for the writer's own chapter track.
    enabled: bool,
    /// Samples of a subtitle track added whole (`add_subtitle_track`): (start, duration, encoded
    /// sample) in the media timescale, sorted and non-overlapping. Empty samples for the gaps
    /// between them are written around them at finish, as a timecode or chapter track's samples
    /// are. `None` on every other track, whose samples the caller writes with `write_sample`.
    auto_subtitles: Option<Vec<(u64, u32, Vec<u8>)>>,
}

/// Options for [`Mp4Writer::add_subtitle_track`]: where a timed-text track sits and whether a
/// player presents it by default. The samples themselves are the caller's, already encoded with
/// the track's sample codec (for 3GPP timed text, `craft_captions::mov_text::write_sample` of
/// `cue_to_sample` per cue), each with its start in the track's timescale; the writer fills the
/// silences between them with empty samples. This crate does not depend on the captions codec
/// crates: they depend on this one.
#[derive(Clone, Debug)]
pub struct SubtitleOptions {
    /// Media timescale of the subtitle track, in ticks per second; sample starts and durations
    /// handed to `add_subtitle_track` are in it.
    pub timescale: u32,
    /// ISO 639-2/T language of the track; a value that is not three lowercase letters is written
    /// as `und` (see [`TrackConfig::language`]).
    pub language: String,
    /// The `tkhd` enabled flag: the track is presented by default when `true`, and only when a
    /// player selects it when `false`.
    pub enabled: bool,
    /// `hdlr` name; "SubtitleHandler" when `None`.
    pub handler_name: Option<String>,
}

impl Default for SubtitleOptions {
    fn default() -> Self {
        SubtitleOptions { timescale: 1000, language: "und".into(), enabled: true, handler_name: None }
    }
}

impl SubtitleOptions {
    /// Options for a subtitle track with media `timescale` ticks per second, language `und`,
    /// presented by default.
    pub fn new(timescale: u32) -> Self {
        SubtitleOptions { timescale, ..Self::default() }
    }
}

fn pack_language(lang: &str) -> u16 {
    let b = lang.as_bytes();
    if b.len() == 3 && b.iter().all(|c| c.is_ascii_lowercase()) {
        (((b[0] - 0x60) as u16) << 10) | (((b[1] - 0x60) as u16) << 5) | ((b[2] - 0x60) as u16)
    } else {
        0x55C4 // "und"
    }
}

fn rescale(v: u64, from: u32, to: u32) -> u64 {
    if from == 0 {
        return 0;
    }
    (v as u128 * to as u128 / from as u128).min(u64::MAX as u128) as u64
}

fn validate_track(entry: &SampleEntry, timescale: u32) -> Result<Option<u32>> {
    if timescale == 0 {
        return Err(Error::Mux("timescale must be non-zero".into()));
    }
    if let CodecConfig::Pcm(p) = &entry.codec {
        if p.bits == 0 || p.channels == 0 {
            return Err(Error::Mux("PCM needs bits and channels".into()));
        }
        if (p.sample_rate - timescale as f64).abs() > 0.5 {
            return Err(Error::Mux("PCM track timescale must equal the sample rate".into()));
        }
        return Ok(Some(p.bytes_per_frame()));
    }
    Ok(None)
}

mod boxes;
mod fragmented;
mod progressive;

pub use fragmented::FragmentedWriter;
pub use progressive::Mp4Writer;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::isobmff::codec::AvcConfig;
    use std::io::Cursor;

    fn avc_entry() -> SampleEntry {
        SampleEntry::avc(AvcConfig::new(vec![vec![0x67, 0x42, 0, 0x1E]], vec![vec![0x68, 0xCE]], 4), 64, 48)
    }

    #[test]
    fn faststart_reports_progress_and_can_stop_during_media_relocation() {
        let media = vec![0x31; 2 * 1024 * 1024 + 19];
        let movie = || {
            let mut writer = Mp4Writer::new(Cursor::new(Vec::new()), WriterOptions::new(Brand::Mp4)).unwrap();
            let video = writer.add_track(TrackConfig::new(avc_entry(), 1000)).unwrap();
            writer.write_sample(video, WriteSample { data: &media, duration: 1000, composition_offset: 0, is_sync: true }).unwrap();
            writer
        };
        let mut checkpoints = Vec::new();
        let stopped = movie()
            .finish_faststart_with_progress(|moved, total| {
                checkpoints.push((moved, total));
                moved == 0
            })
            .unwrap();
        assert!(stopped.is_none(), "stopping leaves no finished movie");
        assert_eq!(checkpoints.len(), 2, "stop after the first relocated chunk");
        let total = checkpoints[0].1;
        assert_eq!(checkpoints[0].0, 0);
        assert!(checkpoints[1].0 > 0 && checkpoints[1].0 < total);

        let mut moved = Vec::new();
        let complete = movie()
            .finish_faststart_with_progress(|bytes, target| {
                assert_eq!(target, total);
                moved.push(bytes);
                true
            })
            .unwrap()
            .unwrap()
            .into_inner();
        assert_eq!(moved.first(), Some(&0));
        assert_eq!(moved.last(), Some(&total));
        assert!(moved.windows(2).all(|pair| pair[0] < pair[1]));
        assert!(moved.len() > checkpoints.len());
        assert_eq!(complete, movie().finish_faststart().unwrap().into_inner());
        let file = crate::isobmff::open(complete.as_slice()).unwrap();
        assert_eq!(file.read_sample(complete.as_slice(), 0, 0).unwrap(), media);
    }

    fn chaptered(brand: Brand, chapters: Vec<Chapter>, fast: bool) -> Vec<u8> {
        let mut opts = WriterOptions::new(brand);
        opts.chapters = chapters;
        let mut w = Mp4Writer::new(Cursor::new(Vec::new()), opts).unwrap();
        let v = w.add_track(TrackConfig::new(avc_entry(), 12800)).unwrap();
        // 100 frames of 512 / 12800 s = 4 s
        for i in 0..100u32 {
            w.write_sample(v, WriteSample { data: &[1, 2, 3], duration: 512, composition_offset: 0, is_sync: i % 25 == 0 }).unwrap();
        }
        if fast { w.finish_faststart() } else { w.finish() }.unwrap().into_inner()
    }

    fn ch(start: u64, title: &str) -> Chapter {
        Chapter { start, title: title.into() }
    }

    #[test]
    fn chapters_are_written_as_quicktime_track_and_chpl() {
        for brand in [Brand::Mp4, Brand::Mov] {
            for fast in [false, true] {
                let out = chaptered(brand, vec![ch(2500, "Zwei"), ch(0, "Eins"), ch(1000, "日本語")], fast);
                let f = crate::isobmff::open(out.as_slice()).unwrap();
                let want = vec![ch(0, "Eins"), ch(1000, "日本語"), ch(2500, "Zwei")];
                assert_eq!(f.chpl_chapters, want, "{brand:?} chpl");
                assert_eq!(f.read_chapters(out.as_slice()).unwrap(), want, "{brand:?} chapter track");
                // the text track: disabled, referenced by the video track's tref/chap, lasting the movie
                assert_eq!(f.tracks.len(), 2);
                let t = &f.tracks[1];
                assert_eq!(t.handler, b"text");
                assert!(!t.enabled);
                assert_eq!(f.tracks[0].references, vec![(crate::isobmff::FourCc(*b"chap"), vec![t.id])]);
                let durs: Vec<u32> = t.samples.iter().map(|s| s.duration).collect();
                assert_eq!(durs, vec![1000, 1500, 1500]);
                assert_eq!(f.duration, 4000);
                // the video still reads back
                assert_eq!(f.tracks[0].samples.len(), 100);
                assert_eq!(f.read_sample(out.as_slice(), 0, 99).unwrap(), vec![1, 2, 3]);
            }
        }
    }

    /// The media time (chapter track timescale) of `movie` ticks.
    fn chapter_media_time(f: &crate::isobmff::Mp4File, movie: u64) -> i64 {
        (u128::from(movie) * u128::from(f.tracks[1].timescale) / u128::from(f.timescale)) as i64
    }

    #[test]
    fn chapters_are_clipped_to_the_chapter_tracks_edit() {
        let out = chaptered(Brand::Mp4, vec![ch(0, "A"), ch(1000, "B"), ch(2000, "C"), ch(3000, "D")], false);
        let mut f = crate::isobmff::open(out.as_slice()).unwrap();
        // the edit starts inside B and ends inside C: A and D are outside, B begins at zero
        let from = chapter_media_time(&f, 1500);
        f.tracks[1].edits = vec![crate::isobmff::Edit { segment_duration: 1000, media_time: from, media_rate: 0x0001_0000 }];
        f.tracks[1].edit_offset = -from;
        assert_eq!(f.read_chapters(out.as_slice()).unwrap(), vec![ch(0, "B"), ch(500, "C")]);
    }

    #[test]
    fn a_hostile_chapter_sample_is_cut_and_read_only_in_part() {
        let mut out = chaptered(Brand::Mp4, vec![ch(0, "A"), ch(1000, "B")], false);
        let mut f = crate::isobmff::open(out.as_slice()).unwrap();
        let offset = out.len() as u64;
        out.extend_from_slice(&3000u16.to_be_bytes());
        out.extend_from_slice(&[b'x'; 3000]);
        // a long title is cut, and a declared size past the end of the file reads only what is needed
        f.tracks[1].samples[0].offset = offset;
        f.tracks[1].samples[0].size = 3002;
        f.tracks[1].samples[1].offset = offset;
        f.tracks[1].samples[1].size = u32::MAX;
        out.extend_from_slice(&[0; 4098]);
        let v = f.read_chapters(out.as_slice()).unwrap();
        assert_eq!(v.len(), 2);
        assert!(v.iter().all(|c| c.title.len() == crate::isobmff::MAX_CHAPTER_TITLE_BYTES), "{:?}", v[0].title.len());
    }

    #[test]
    fn hostile_chapters_do_not_break_the_file() {
        let long = "x".repeat(10_000);
        let chapters = vec![ch(0, ""), ch(0, "dup"), ch(4000, "at the end"), ch(u64::MAX, "far"), ch(10, &long), ch(20, "a\0b\nc")];
        let out = chaptered(Brand::Mov, chapters, true);
        let f = crate::isobmff::open(out.as_slice()).unwrap();
        let got = f.read_chapters(out.as_slice()).unwrap();
        assert_eq!(got.iter().map(|c| c.start).collect::<Vec<_>>(), vec![0, 10, 20]);
        assert_eq!(got[0].title, "");
        assert_eq!(got[1].title.len(), crate::isobmff::MAX_CHAPTER_TITLE_BYTES);
        assert_eq!(got[2].title, "a b c");
        assert_eq!(f.chpl_chapters, got);
        // all chapters past the end: no chapter track, no chpl
        let out = chaptered(Brand::Mp4, vec![ch(9000, "gone")], false);
        let f = crate::isobmff::open(out.as_slice()).unwrap();
        assert_eq!(f.tracks.len(), 1);
        assert!(f.chpl_chapters.is_empty() && f.read_chapters(out.as_slice()).unwrap().is_empty());
        // over the cap
        let many: Vec<Chapter> = (0..1000).map(|i| ch(i * 3, "c")).collect();
        let out = chaptered(Brand::Mp4, many, false);
        let f = crate::isobmff::open(out.as_slice()).unwrap();
        assert_eq!(f.read_chapters(out.as_slice()).unwrap().len(), crate::isobmff::MAX_CHAPTERS);
        assert_eq!(f.chpl_chapters.len(), crate::isobmff::MAX_CHAPTERS);
    }

    /// A `tx3g` entry built the way a host builds one from the timed-text codec's configuration:
    /// its serialization behind the standard 6 reserved bytes and data reference index.
    fn tx3g_entry(config: &craft_captions::mov_text::Tx3gConfig) -> SampleEntry {
        let mut raw = vec![0; 6];
        raw.extend_from_slice(&1u16.to_be_bytes());
        raw.extend_from_slice(&config.write());
        SampleEntry::tx3g_raw(raw)
    }

    /// One cue encoded with the timed-text sample codec (`cue_to_sample`, then `write_sample`).
    fn cue_bytes(text: &str) -> Vec<u8> {
        let cue = craft_captions::Cue { text: text.into(), ..Default::default() };
        craft_captions::mov_text::write_sample(&craft_captions::mov_text::cue_to_sample(&cue)).unwrap()
    }

    /// The movie of the subtitle tests: a video track, then a subtitle track added whole (samples
    /// in a 1000 tick timescale: silence, a styled cue, silence, a Unicode cue).
    fn subtitled(brand: Brand, fast: bool, enabled: bool) -> (Vec<u8>, craft_captions::mov_text::Tx3gConfig) {
        let config = craft_captions::mov_text::Tx3gConfig {
            background_color: [10, 20, 30, 255],
            default_style: craft_captions::mov_text::StyleRecord { font_size: 20, ..Default::default() },
            fonts: vec![(1, "Serif".into())],
            ..Default::default()
        };
        let mut w = Mp4Writer::new(Cursor::new(Vec::new()), WriterOptions::new(brand)).unwrap();
        let v = w.add_track(TrackConfig::new(avc_entry(), 1000)).unwrap();
        for i in 0..4u8 {
            w.write_sample(v, WriteSample { data: &[i + 1; 10], duration: 1000, composition_offset: 0, is_sync: true }).unwrap();
        }
        let opts = SubtitleOptions { language: "eng".into(), enabled, ..SubtitleOptions::new(1000) };
        let samples = vec![(500, 1000, cue_bytes("First <b>bold</b>")), (2500, 1500, cue_bytes("日本語 🎬 — Привет"))];
        let s = w.add_subtitle_track(tx3g_entry(&config), samples, opts).unwrap();
        assert_eq!(s, 1);
        (if fast { w.finish_faststart() } else { w.finish() }.unwrap().into_inner(), config)
    }

    #[test]
    fn subtitle_track_preserves_cue_timing_gaps_text_and_entry() {
        for brand in [Brand::Mp4, Brand::Mov] {
            for fast in [false, true] {
                let (out, config) = subtitled(brand, fast, true);
                let f = crate::isobmff::open(out.as_slice()).unwrap();
                assert_eq!(f.tracks.len(), 2, "{brand:?} faststart {fast}");
                let t = &f.tracks[1];
                assert_eq!(t.kind, crate::isobmff::TrackKind::Subtitle, "{brand:?}");
                assert_eq!(t.handler, b"text");
                assert!(t.enabled);
                assert_eq!(t.language, "eng");
                assert_eq!(t.timescale, 1000);
                assert_eq!(t.entries[0].format, b"tx3g");
                // the entry is the codec configuration the host built, byte for byte after its header
                let CodecConfig::Unknown { raw, .. } = &t.entries[0].codec else { panic!("tx3g entry reads as its raw payload") };
                assert_eq!(craft_captions::mov_text::Tx3gConfig::parse(&raw[8..]).unwrap(), config);
                // silence before the first cue and between cues is an empty sample: the cues keep
                // the starts and durations they were given
                let timing: Vec<(i64, u32)> = t.samples.iter().map(|s| (s.pts, s.duration)).collect();
                assert_eq!(timing, [(0, 500), (500, 1000), (1500, 1000), (2500, 1500)], "{brand:?} faststart {fast}");
                assert_eq!(f.read_sample(out.as_slice(), 1, 0).unwrap(), [0, 0]);
                assert_eq!(f.read_sample(out.as_slice(), 1, 2).unwrap(), [0, 0]);
                let first = craft_captions::mov_text::read_sample(&f.read_sample(out.as_slice(), 1, 1).unwrap()).unwrap();
                assert_eq!(craft_captions::mov_text::sample_to_markup(&first), "First <b>bold</b>");
                let second = craft_captions::mov_text::read_sample(&f.read_sample(out.as_slice(), 1, 3).unwrap()).unwrap();
                assert_eq!(second.text, "日本語 🎬 — Привет");
                // the video track is untouched
                assert_eq!(f.tracks[0].kind, crate::isobmff::TrackKind::Video);
                assert_eq!(f.tracks[0].samples.len(), 4);
                assert_eq!(f.read_sample(out.as_slice(), 0, 3).unwrap(), [4; 10]);
                assert_eq!(f.duration, 4000);
            }
        }
    }

    #[test]
    fn subtitle_track_enabled_flag_and_raw_samples() {
        // added whole, disabled: in the movie, not presented by default, still selectable
        let (out, _) = subtitled(Brand::Mp4, false, false);
        let f = crate::isobmff::open(out.as_slice()).unwrap();
        assert_eq!(f.tracks[1].kind, crate::isobmff::TrackKind::Subtitle);
        assert!(!f.tracks[1].enabled);
        assert_eq!(f.tracks[1].samples.len(), 4);
        // fed sample by sample on a plain tx3g_raw track (the remux shape), enabled by default
        let mut w = Mp4Writer::new(Cursor::new(Vec::new()), WriterOptions::new(Brand::Mp4)).unwrap();
        let cfg = TrackConfig::new(tx3g_entry(&craft_captions::mov_text::Tx3gConfig::default()), 1000);
        let s = w.add_track(cfg).unwrap();
        let gap = [0, 0];
        w.write_sample(s, WriteSample { data: &gap, duration: 250, composition_offset: 0, is_sync: true }).unwrap();
        let cue = cue_bytes("Raw cue");
        w.write_sample(s, WriteSample { data: &cue, duration: 750, composition_offset: 0, is_sync: true }).unwrap();
        let out = w.finish().unwrap().into_inner();
        let f = crate::isobmff::open(out.as_slice()).unwrap();
        let t = &f.tracks[0];
        assert_eq!(t.kind, crate::isobmff::TrackKind::Subtitle);
        assert!(t.enabled);
        assert_eq!(t.samples.iter().map(|s| (s.pts, s.duration)).collect::<Vec<_>>(), [(0, 250), (250, 750)]);
        assert_eq!(craft_captions::mov_text::read_sample(&f.read_sample(out.as_slice(), 0, 1).unwrap()).unwrap().text, "Raw cue");
    }

    /// A struct literal written against the pre-subtitle `TrackConfig` field set (plus the
    /// later `name`) still compiles: the subtitle work must not add fields callers must name.
    #[test]
    fn legacy_track_config_literal_still_compiles() {
        let cfg = TrackConfig {
            entry: avc_entry(),
            timescale: 1000,
            language: "und".into(),
            edits: Vec::new(),
            media_start: None,
            handler_name: None,
            name: None,
            roll_distance: None,
        };
        assert_eq!(cfg.timescale, 1000);
        assert!(cfg.name.is_none());
    }

    /// The subtitle sample-size gate: at the limit passes, past it is an error — checked on
    /// the length value alone, so the refusal path needs no multi-gigabyte allocation.
    #[test]
    fn subtitle_sample_size_rejects_oversized_samples() {
        assert_eq!(subtitle_sample_size(0).unwrap(), 0);
        assert_eq!(subtitle_sample_size(u64::from(u32::MAX)).unwrap(), u32::MAX);
        assert!(matches!(subtitle_sample_size(u64::from(u32::MAX) + 1), Err(Error::Mux(_))));
        assert!(matches!(subtitle_sample_size(u64::MAX), Err(Error::Mux(_))));
    }

    #[test]
    fn subtitle_track_bad_input_and_overlaps() {
        let mut w = Mp4Writer::new(Cursor::new(Vec::new()), WriterOptions::new(Brand::Mp4)).unwrap();
        let entry = tx3g_entry(&craft_captions::mov_text::Tx3gConfig::default());
        // no samples, only zero-length ones, a zero timescale and a non-tx3g entry are refused:
        // nothing is written as if it were a subtitle track
        assert!(matches!(w.add_subtitle_track(entry.clone(), vec![], SubtitleOptions::new(1000)), Err(Error::Mux(_))));
        assert!(matches!(w.add_subtitle_track(entry.clone(), vec![(0, 0, cue_bytes("x"))], SubtitleOptions::new(1000)), Err(Error::Mux(_))));
        assert!(matches!(
            w.add_subtitle_track(entry.clone(), vec![(0, 10, cue_bytes("x"))], SubtitleOptions { timescale: 0, ..SubtitleOptions::default() }),
            Err(Error::Mux(_))
        ));
        assert!(matches!(w.add_subtitle_track(avc_entry(), vec![(0, 10, cue_bytes("x"))], SubtitleOptions::new(1000)), Err(Error::Mux(_))));
        // overlaps are cut: the second sample keeps its end and loses its overlapped start
        let s = w
            .add_subtitle_track(
                entry,
                vec![(500, 1000, cue_bytes("first")), (0, 1000, cue_bytes("zeroth")), (1000, 1000, cue_bytes("second"))],
                SubtitleOptions::new(1000),
            )
            .unwrap();
        let late = cue_bytes("late");
        assert!(matches!(w.write_sample(s, WriteSample { data: &late, duration: 10, composition_offset: 0, is_sync: true }), Err(Error::Mux(_))));
        let out = w.finish().unwrap().into_inner();
        let f = crate::isobmff::open(out.as_slice()).unwrap();
        let t = &f.tracks[0];
        assert_eq!(t.samples.iter().map(|s| (s.pts, s.duration)).collect::<Vec<_>>(), [(0, 1000), (1000, 500), (1500, 500)]);
        let texts: Vec<String> = (0..t.samples.len())
            .map(|i| craft_captions::mov_text::read_sample(&f.read_sample(out.as_slice(), 0, i).unwrap()).unwrap().text)
            .collect();
        assert_eq!(texts, ["zeroth", "first", "second"]);
    }

    /// A subtitle track refused at admission (a silence past 2^32 ticks; the size gate uses the
    /// same pre-`encoded.push` position, see `subtitle_sample_size_rejects_oversized_samples`)
    /// adds no track and writes nothing: the writer's next track index is the one the rejected
    /// track would have taken, and a valid track added after it finishes normally.
    #[test]
    fn a_rejected_subtitle_track_leaves_the_writer_usable() {
        let mut w = Mp4Writer::new(Cursor::new(Vec::new()), WriterOptions::new(Brand::Mp4)).unwrap();
        let entry = tx3g_entry(&craft_captions::mov_text::Tx3gConfig::default());
        let first = w.add_subtitle_track(entry.clone(), vec![(0, 100, cue_bytes("one"))], SubtitleOptions::new(1000)).unwrap();
        assert_eq!(first, 0);
        // The silence before this sample alone is past 2^32 ticks.
        let bad = w.add_subtitle_track(entry.clone(), vec![(u64::from(u32::MAX) + 10, 100, cue_bytes("bad"))], SubtitleOptions::new(1000));
        assert!(matches!(bad, Err(Error::Mux(_))), "{bad:?}");
        // No track was added: the next valid one gets index 1, not 2.
        let second = w.add_subtitle_track(entry, vec![(200, 100, cue_bytes("two"))], SubtitleOptions::new(1000)).unwrap();
        assert_eq!(second, 1, "the refused track left no trace");
        let out = w.finish().unwrap().into_inner();
        let f = crate::isobmff::open(out.as_slice()).unwrap();
        let texts: Vec<String> = (0..2)
            .map(|t| {
                let last = f.tracks[t].samples.len() - 1;
                craft_captions::mov_text::read_sample(&f.read_sample(out.as_slice(), t, last).unwrap()).unwrap().text
            })
            .collect();
        assert_eq!(texts, ["one", "two"]);
        assert_eq!(f.tracks.len(), 2);
    }

    #[test]
    fn subtitle_track_leaves_chapters_audio_and_video_unchanged() {
        let mut opts = WriterOptions::new(Brand::Mp4);
        opts.chapters = vec![ch(0, "Eins"), ch(2000, "Zwei")];
        let mut w = Mp4Writer::new(Cursor::new(Vec::new()), opts).unwrap();
        let v = w.add_track(TrackConfig::new(avc_entry(), 1000)).unwrap();
        let a = w.add_track(TrackConfig::new(SampleEntry::aac(vec![0x11, 0x90], 2, 48_000), 48_000)).unwrap();
        for _ in 0..4 {
            w.write_sample(v, WriteSample { data: &[7; 6], duration: 1000, composition_offset: 0, is_sync: true }).unwrap();
            w.write_sample(a, WriteSample { data: &[3; 8], duration: 48000, composition_offset: 0, is_sync: true }).unwrap();
        }
        let entry = tx3g_entry(&craft_captions::mov_text::Tx3gConfig::default());
        w.add_subtitle_track(entry, vec![(0, 1000, cue_bytes("Caption"))], SubtitleOptions::new(1000)).unwrap();
        let out = w.finish().unwrap().into_inner();
        let f = crate::isobmff::open(out.as_slice()).unwrap();
        // video, audio, subtitle, then the writer's own (disabled) chapter text track
        assert_eq!(f.tracks.len(), 4);
        assert_eq!(f.tracks[0].kind, crate::isobmff::TrackKind::Video);
        assert_eq!(f.tracks[1].kind, crate::isobmff::TrackKind::Audio);
        assert_eq!(f.tracks[2].kind, crate::isobmff::TrackKind::Subtitle);
        assert!(f.tracks[2].enabled);
        assert_eq!(f.tracks[3].handler, b"text");
        assert!(!f.tracks[3].enabled);
        let want = vec![ch(0, "Eins"), ch(2000, "Zwei")];
        assert_eq!(f.read_chapters(out.as_slice()).unwrap(), want);
        assert_eq!(f.chpl_chapters, want);
        assert_eq!(f.read_sample(out.as_slice(), 0, 3).unwrap(), [7; 6]);
        assert_eq!(f.read_sample(out.as_slice(), 1, 3).unwrap(), [3; 8]);
        assert_eq!(f.tracks[1].samples.len(), 4);
        assert_eq!(craft_captions::mov_text::read_sample(&f.read_sample(out.as_slice(), 2, 0).unwrap()).unwrap().text, "Caption");
    }

    /// A sink the test can still read after the writer consumed it, so a failed finish's partial
    /// output is inspectable.
    #[derive(Clone, Debug)]
    struct SharedSink(std::rc::Rc<std::cell::RefCell<Vec<u8>>>, u64);

    impl SharedSink {
        fn new() -> Self {
            Self(std::rc::Rc::new(std::cell::RefCell::new(Vec::new())), 0)
        }
    }

    impl std::io::Write for SharedSink {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            let mut v = self.0.borrow_mut();
            let start = self.1 as usize;
            if v.len() < start + buf.len() {
                v.resize(start + buf.len(), 0);
            }
            v[start..start + buf.len()].copy_from_slice(buf);
            self.1 += buf.len() as u64;
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    impl std::io::Seek for SharedSink {
        fn seek(&mut self, from: std::io::SeekFrom) -> std::io::Result<u64> {
            let len = self.0.borrow().len() as u64;
            self.1 = match from {
                std::io::SeekFrom::Start(p) => p,
                std::io::SeekFrom::End(o) => len.saturating_add_signed(o),
                std::io::SeekFrom::Current(o) => self.1.saturating_add_signed(o),
            };
            Ok(self.1)
        }
    }

    impl std::io::Read for SharedSink {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            let v = self.0.borrow();
            let start = self.1 as usize;
            let n = buf.len().min(v.len().saturating_sub(start));
            buf[..n].copy_from_slice(&v[start..start + n]);
            self.1 += n as u64;
            Ok(n)
        }
    }

    /// A chapter interval that overflows only because an admitted subtitle extended the movie is
    /// refused before the chapter track writes anything: finish errors, and its only added bytes
    /// are the subtitle sample (every chapter sample was validated first). A disabled subtitle is
    /// ignored by default and does not extend the chapter duration at all.
    #[test]
    fn an_overlong_chapter_interval_after_a_long_subtitle_writes_no_chapter_bytes() {
        // Five movie seconds of video; the second chapter sits at eight seconds.
        let chapters = vec![ch(0, "One"), ch(8000, "Two")];
        let movie = |chapters: Vec<Chapter>, video_secs: u32, subtitle: Option<(u32, bool)>, fast: bool| {
            let sink = SharedSink::new();
            let bytes = sink.0.clone();
            let mut opts = WriterOptions::new(Brand::Mp4);
            opts.chapters = chapters;
            let mut w = Mp4Writer::new(sink, opts).unwrap();
            let v = w.add_track(TrackConfig::new(avc_entry(), 1000)).unwrap();
            for _ in 0..video_secs {
                w.write_sample(v, WriteSample { data: &[1, 2, 3], duration: 1000, composition_offset: 0, is_sync: true }).unwrap();
            }
            let mut cue = None;
            if let Some((duration, enabled)) = subtitle {
                // A one tick per second subtitle track.
                let data = cue_bytes("Caption");
                let opts = SubtitleOptions { enabled, ..SubtitleOptions::new(1) };
                w.add_subtitle_track(tx3g_entry(&craft_captions::mov_text::Tx3gConfig::default()), vec![(0, duration, data.clone())], opts).unwrap();
                cue = Some(data);
            }
            let before = bytes.borrow().len();
            let result = if fast { w.finish_faststart() } else { w.finish() };
            (result, bytes, before, cue)
        };

        for fast in [false, true] {
            // The chapters fit a five-second movie on their own.
            assert!(movie(chapters.clone(), 5, None, fast).0.is_ok(), "faststart {fast}");

            // A disabled ten-second subtitle is still in the movie and selectable, so the
            // movie spans ten seconds and the chapter at eight seconds stays; a cutoff at the
            // enabled tracks' five seconds would silently drop it.
            let (finished, bytes, _, _) = movie(chapters.clone(), 5, Some((10, false)), fast);
            assert!(finished.is_ok(), "faststart {fast}: {finished:?}");
            let out = bytes.borrow();
            let f = crate::isobmff::open(out.as_slice()).unwrap();
            let read = f.read_chapters(out.as_slice()).unwrap();
            assert!(read.iter().any(|c| c.start == 8000), "faststart {fast}: a marker inside the movie survives: {read:?}");
            drop(out);

            // A hostile subtitle past the 32-bit sample duration: a chapter error before any
            // chapter bytes, whether the track is presented or not.
            for enabled in [false, true] {
                let (finished, bytes, before, cue) = movie(chapters.clone(), 5, Some((u32::MAX, enabled)), fast);
                match finished {
                    Err(Error::Mux(msg)) => assert!(msg.contains("chapter"), "faststart {fast}: {msg}"),
                    other => panic!("faststart {fast}: expected a chapter error, got {other:?}"),
                }
                let out = bytes.borrow();
                assert_eq!(
                    out.len() - before,
                    cue.expect("the subtitle was added").len(),
                    "faststart {fast} enabled {enabled}: only the subtitle sample was written before the chapter validation failed"
                );
            }
        }
    }

    #[test]
    fn fragmented_writer_carries_a_subtitle_track() {
        let mut w = FragmentedWriter::new(Cursor::new(Vec::new()), WriterOptions::new(Brand::Mp4));
        let v = w.add_track(TrackConfig::new(avc_entry(), 1000)).unwrap();
        let s = w.add_track(TrackConfig::new(tx3g_entry(&craft_captions::mov_text::Tx3gConfig::default()), 1000)).unwrap();
        w.write_sample(v, WriteSample { data: &[9; 10], duration: 2000, composition_offset: 0, is_sync: true }).unwrap();
        let gap = [0, 0];
        w.write_sample(s, WriteSample { data: &gap, duration: 500, composition_offset: 0, is_sync: true }).unwrap();
        let cue = cue_bytes("Fragment cue");
        w.write_sample(s, WriteSample { data: &cue, duration: 1000, composition_offset: 0, is_sync: true }).unwrap();
        let out = w.finish().unwrap().into_inner();
        let f = crate::isobmff::open(out.as_slice()).unwrap();
        let t = &f.tracks[1];
        assert_eq!(t.kind, crate::isobmff::TrackKind::Subtitle);
        assert_eq!(t.handler, b"text");
        assert!(t.enabled);
        assert_eq!(t.samples.iter().map(|s| (s.pts, s.duration)).collect::<Vec<_>>(), [(0, 500), (500, 1000)]);
        assert_eq!(craft_captions::mov_text::read_sample(&f.read_sample(out.as_slice(), 1, 1).unwrap()).unwrap().text, "Fragment cue");
        assert_eq!(f.read_sample(out.as_slice(), 0, 0).unwrap(), [9; 10]);
    }

    /// `roll_distance` puts every sample in one `roll` group; without it, or without samples,
    /// the track has no sample group.
    #[test]
    fn roll_distance_is_a_sample_group_over_every_sample() {
        let file = |roll: Option<i16>, samples: u32| {
            let mut w = Mp4Writer::new(Cursor::new(Vec::new()), WriterOptions::new(Brand::Mp4)).unwrap();
            let mut cfg = TrackConfig::new(SampleEntry::aac(vec![0x11, 0x90], 2, 48_000), 48_000);
            cfg.roll_distance = roll;
            let t = w.add_track(cfg).unwrap();
            for _ in 0..samples {
                w.write_sample(t, WriteSample { data: &[0; 8], duration: 1024, composition_offset: 0, is_sync: true }).unwrap();
            }
            w.finish().unwrap().into_inner()
        };
        let out = file(Some(-1), 5);
        let f = crate::isobmff::open(out.as_slice()).unwrap();
        let groups = &f.tracks[0].sample_groups;
        assert_eq!(groups.len(), 1);
        assert_eq!((groups[0].grouping_type, groups[0].runs.as_slice()), (crate::isobmff::FourCc(*b"roll"), [(5, 1)].as_slice()));
        assert_eq!(groups[0].descriptions, [(-1i16).to_be_bytes().to_vec()]);
        assert_eq!(f.tracks[0].samples.len(), 5);
        for out in [file(None, 5), file(Some(-1), 0)] {
            assert!(crate::isobmff::open(out.as_slice()).unwrap().tracks[0].sample_groups.is_empty());
        }
        // The boxes as ISO/IEC 14496-12 §8.9 has them (and ffmpeg writes them): `sgpd` version 1
        // with a default description length of 2, one description; `sbgp` version 0, one run.
        let sgpd = [&26u32.to_be_bytes()[..], b"sgpd", &[1, 0, 0, 0], b"roll", &[0, 0, 0, 2, 0, 0, 0, 1, 0xFF, 0xFF]].concat();
        let sbgp = [&28u32.to_be_bytes()[..], b"sbgp", &[0, 0, 0, 0], b"roll", &[0, 0, 0, 1, 0, 0, 0, 5, 0, 0, 0, 1]].concat();
        let both = [sgpd, sbgp].concat();
        assert!(out.windows(both.len()).any(|w| w == both));
    }

    /// Both writers store the creation time in the movie and every track, past 2040 in the 64-bit
    /// header fields, and the fields after it still read back.
    #[test]
    fn the_creation_time_reads_back_from_the_movie_and_its_tracks() {
        for created in [None, Some(1), Some(u64::from(u32::MAX)), Some(u64::from(u32::MAX) + 1)] {
            let opts = WriterOptions::new(Brand::Mp4);
            let config = TrackConfig::new(avc_entry(), 12800);
            let sample = WriteSample { data: &[1], duration: 512, composition_offset: 0, is_sync: true };
            let mut whole = Mp4Writer::new(Cursor::new(Vec::new()), opts.clone()).unwrap();
            whole.set_creation_time(created);
            whole.add_track(config.clone()).unwrap();
            whole.write_sample(0, sample).unwrap();
            let mut fragmented = FragmentedWriter::new(Vec::new(), opts);
            fragmented.set_creation_time(created).unwrap();
            fragmented.add_track(config).unwrap();
            fragmented.write_sample(0, sample).unwrap();
            fragmented.flush_fragment().unwrap();
            assert!(matches!(fragmented.set_creation_time(Some(2)), Err(Error::Mux(_))), "the header is already written");
            for out in [whole.finish().unwrap().into_inner(), fragmented.finish().unwrap()] {
                let f = crate::isobmff::open(out.as_slice()).unwrap();
                let t = &f.tracks[0];
                assert_eq!(f.read_creation_time(out.as_slice()).unwrap(), created);
                assert_eq!(f.read_track_creation_time(out.as_slice(), t.id).unwrap(), created);
                assert_eq!((f.timescale, t.id, t.timescale, t.duration, t.width), (1000, 1, 12800, 512, 64));
            }
        }
    }

    /// A writer positioned where the header's end would pass `u64::MAX` is refused, not overflowed.
    #[test]
    fn a_writer_at_the_end_of_the_position_range_is_refused() {
        for back in [0, 1, 10, 27] {
            let mut bytes = [0u8; 8];
            let mut sink = Cursor::new(&mut bytes[..]);
            sink.set_position(u64::MAX - back);
            assert!(matches!(Mp4Writer::new(sink, WriterOptions::new(Brand::Mp4)), Err(Error::Mux(_))), "{back} before the end");
        }
    }

    /// A writer that keeps taking bytes where positions end makes writing fail, not overflow.
    #[test]
    fn samples_past_the_last_position_are_refused() {
        struct Endless(u64);
        impl Write for Endless {
            fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
                self.0 = self.0.wrapping_add(data.len() as u64);
                Ok(data.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        impl Seek for Endless {
            fn seek(&mut self, _: SeekFrom) -> std::io::Result<u64> {
                Ok(self.0)
            }
        }
        let mut w = Mp4Writer::new(Endless(u64::MAX - 100), WriterOptions::new(Brand::Mp4)).unwrap();
        let v = w.add_track(TrackConfig::new(avc_entry(), 1000)).unwrap();
        let sample = WriteSample { data: &[0; 40], duration: 40, composition_offset: 0, is_sync: true };
        w.write_sample(v, sample).unwrap();
        assert!(matches!(w.write_sample(v, sample), Err(Error::Mux(_))));
    }

    /// A file begun in the middle of a writer is a file from there: its chunk offsets count from
    /// its own first byte, with `moov` at the end or in front, a timecode track and chapters.
    #[test]
    fn a_file_begun_mid_writer_has_offsets_from_its_start() {
        let file = |prefix: usize, faststart: bool| {
            let mut sink = Cursor::new(vec![0xAA; prefix]);
            sink.set_position(prefix as u64);
            let mut opts = WriterOptions::new(Brand::Mov);
            opts.chapters = vec![Chapter { start: 0, title: "one".into() }];
            let mut w = Mp4Writer::new(sink, opts).unwrap();
            let v = w.add_track(TrackConfig::new(avc_entry(), 1000)).unwrap();
            let tc = TimecodeConfig { timescale: 1000, frame_duration: 40, frames_per_second: 25, ..Default::default() };
            w.add_timecode_track(v, tc, 7).unwrap();
            for i in 0..4u8 {
                w.write_sample(v, WriteSample { data: &[i + 1; 10], duration: 40, composition_offset: 0, is_sync: true }).unwrap();
            }
            let out = if faststart { w.finish_faststart() } else { w.finish() }.unwrap();
            assert_eq!(out.position(), out.get_ref().len() as u64);
            out.into_inner()
        };
        for faststart in [false, true] {
            let (plain, offset) = (file(0, faststart), file(100, faststart));
            assert!(offset[..100].iter().all(|&b| b == 0xAA));
            assert!(offset[100..] == plain, "faststart {faststart}");
            let f = crate::isobmff::open(plain.as_slice()).unwrap();
            assert_eq!(f.tracks.len(), 3);
            for i in 0..4 {
                assert_eq!(f.read_sample(plain.as_slice(), 0, i).unwrap(), vec![i as u8 + 1; 10]);
            }
            assert_eq!(f.read_sample(plain.as_slice(), 1, 0).unwrap(), 7u32.to_be_bytes());
        }
    }

    #[test]
    fn ftyp_appends_custom_compatible_brands_without_duplicates() {
        let mut opts = WriterOptions::new(Brand::Mp4);
        opts.compatible_brands = vec![*b"av01", *b"isom", *b"av01"];
        let mut w = Mp4Writer::new(Cursor::new(Vec::new()), opts).unwrap();
        let v = w.add_track(TrackConfig::new(avc_entry(), 1000)).unwrap();
        w.write_sample(v, WriteSample { data: &[1; 4], duration: 40, composition_offset: 0, is_sync: true }).unwrap();
        let out = w.finish().unwrap().into_inner();
        let size = u32::from_be_bytes(out[0..4].try_into().unwrap()) as usize;
        assert_eq!(&out[4..8], b"ftyp");
        let (brands, rest) = out[16..size].as_chunks::<4>();
        assert!(rest.is_empty());
        assert!(brands.contains(b"av01"), "missing av01 in {brands:?}");
        assert_eq!(brands.iter().filter(|&&b| b == *b"isom").count(), 1);
    }
}
