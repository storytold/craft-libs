//! Segment-level metadata: Info, SeekHead, Cues, Chapters, Tags, Attachments — types and parsers
//! for their in-memory element data.

use crate::matroska::codec::map_codec;
use crate::matroska::dolby_vision::parse_dolby_vision;
use crate::matroska::ebml::{Children, float, int, string, uint};
use crate::matroska::ids::{
    ALPHA_MODE, AUDIO, BIT_DEPTH, BITS_PER_CHANNEL, CB_SUBSAMPLING_HORZ, CB_SUBSAMPLING_VERT, CHANNELS, CHAP_COUNTRY, CHAP_LANGUAGE,
    CHAP_LANGUAGE_BCP47, CHAP_STRING, CHAPTER_ATOM, CHAPTER_DISPLAY, CHAPTER_FLAG_ENABLED, CHAPTER_FLAG_HIDDEN, CHAPTER_STRING_UID, CHAPTER_TIME_END,
    CHAPTER_TIME_START, CHAPTER_UID, CHROMA_SITING_HORZ, CHROMA_SITING_VERT, CHROMA_SUBSAMPLING_HORZ, CHROMA_SUBSAMPLING_VERT, CODEC_DELAY, CODEC_ID,
    CODEC_NAME, CODEC_PRIVATE, COLOUR, COLOUR_SPACE, CONTENT_COMP_ALGO, CONTENT_COMP_SETTINGS, CONTENT_COMPRESSION, CONTENT_ENCODING,
    CONTENT_ENCODING_ORDER, CONTENT_ENCODING_SCOPE, CONTENT_ENCODING_TYPE, CONTENT_ENCODINGS, CUE_BLOCK_NUMBER, CUE_CLUSTER_POSITION, CUE_DURATION,
    CUE_POINT, CUE_RELATIVE_POSITION, CUE_TIME, CUE_TRACK, CUE_TRACK_POSITIONS, DATE_UTC, DEFAULT_DURATION, DISPLAY_HEIGHT, DISPLAY_UNIT,
    DISPLAY_WIDTH, DURATION, EDITION_ENTRY, EDITION_FLAG_DEFAULT, EDITION_FLAG_HIDDEN, EDITION_FLAG_ORDERED, EDITION_UID, FIELD_ORDER, FLAG_DEFAULT,
    FLAG_ENABLED, FLAG_FORCED, FLAG_HEARING_IMPAIRED, FLAG_INTERLACED, FLAG_LACING, LANGUAGE, LANGUAGE_BCP47, LUMINANCE_MAX, LUMINANCE_MIN,
    MASTERING_METADATA, MATRIX_COEFFICIENTS, MAX_CLL, MAX_FALL, MUXING_APP, NAME, OUTPUT_SAMPLING_FREQUENCY, PIXEL_CROP_BOTTOM, PIXEL_CROP_LEFT,
    PIXEL_CROP_RIGHT, PIXEL_CROP_TOP, PIXEL_HEIGHT, PIXEL_WIDTH, PRIMARIES, PRIMARY_B_X, PRIMARY_B_Y, PRIMARY_G_X, PRIMARY_G_Y, PRIMARY_R_X,
    PRIMARY_R_Y, PROJECTION, PROJECTION_POSE_PITCH, PROJECTION_POSE_ROLL, PROJECTION_POSE_YAW, PROJECTION_TYPE, RANGE, SAMPLING_FREQUENCY, SEEK,
    SEEK_ID, SEEK_POSITION, SEEK_PRE_ROLL, SEGMENT_UUID, SIMPLE_TAG, STEREO_MODE, TAG, TAG_ATTACHMENT_UID, TAG_BINARY, TAG_CHAPTER_UID, TAG_DEFAULT,
    TAG_EDITION_UID, TAG_LANGUAGE, TAG_NAME, TAG_STRING, TAG_TRACK_UID, TARGET_TYPE, TARGET_TYPE_VALUE, TARGETS, TIMESTAMP_SCALE, TITLE, TRACK_ENTRY,
    TRACK_NUMBER, TRACK_TYPE, TRACK_UID, TRANSFER_CHARACTERISTICS, VIDEO, WHITE_POINT_X, WHITE_POINT_Y, WRITING_APP,
};
use crate::matroska::track::{AudioInfo, Color, ContentEncoding, MasteringMetadata, Projection, Track, TrackKind, VideoInfo, gcd};

// A malformed Matroska file may contain arbitrarily deep ChapterAtom and SimpleTag chains.
const MAX_META_DEPTH: usize = 64;
/// Longest header-stripping prefix accepted. It is copied in front of every frame, laced
/// zero-length frames included, so its length multiplies what a small file can make a reader
/// produce. Real files strip a few bytes of codec header; a longer one is treated as an
/// unsupported compression and its frames are not reconstructed.
const MAX_STRIPPED_HEADER: usize = 256;
/// Most `ContentEncoding` entries a track may list. A muxer writes one or two (compression,
/// encryption); readers check the whole chain for every frame they return, so a longer chain
/// would multiply that work by the frame count. A track with more is treated as having an
/// unsupported compression, and its frames are returned as stored.
const MAX_CONTENT_ENCODINGS: usize = 16;
/// Largest accepted `TimestampScale` (about 4.3 s per tick). It keeps tick to nanosecond
/// arithmetic on 64-bit timestamps within `i128`.
const MAX_TIMESTAMP_SCALE: u64 = 1 << 32;

/// `Info` element.
#[derive(Clone, Debug, PartialEq)]
pub struct SegmentInfo {
    /// Nanoseconds per timestamp tick (default 1 000 000 = 1 ms). A file's value above 2^32 is
    /// ignored.
    pub timestamp_scale: u64,
    /// `Duration` in timestamp ticks (float), if present.
    pub duration: Option<f64>,
    /// `Title`, if present.
    pub title: Option<String>,
    /// `MuxingApp` string.
    pub muxing_app: String,
    /// `WritingApp` string.
    pub writing_app: String,
    /// `DateUTC`: nanoseconds since 2001-01-01T00:00:00 UTC.
    pub date_utc: Option<i64>,
    /// `SegmentUUID`, if present.
    pub segment_uuid: Option<[u8; 16]>,
}

impl Default for SegmentInfo {
    fn default() -> Self {
        Self {
            timestamp_scale: 1_000_000,
            duration: None,
            title: None,
            muxing_app: String::new(),
            writing_app: String::new(),
            date_utc: None,
            segment_uuid: None,
        }
    }
}

/// One `SeekHead` entry: level-1 element ID and its position relative to the Segment data start.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SeekEntry {
    /// Element ID of the referenced level-1 element.
    pub id: u32,
    /// Position of the element, relative to the Segment data start.
    pub position: u64,
}

/// One `CueTrackPositions` of a `CuePoint`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CuePosition {
    /// `CueTrack`: the `TrackNumber` the cue applies to.
    pub track: u64,
    /// Cluster position relative to the Segment data start.
    pub cluster_position: u64,
    /// Block position relative to the Cluster data start.
    pub relative_position: Option<u64>,
    /// `CueBlockNumber`: 1-based block index within the Cluster, if present.
    pub block_number: Option<u64>,
    /// `CueDuration` in timestamp ticks, if present.
    pub duration: Option<u64>,
}

/// One `CuePoint`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CuePoint {
    /// In timestamp ticks.
    pub time: u64,
    /// Positions for this time, one per track.
    pub positions: Vec<CuePosition>,
}

/// A cluster found while scanning.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClusterInfo {
    /// Absolute offset of the Cluster element header.
    pub offset: u64,
    /// Absolute offset of the first child.
    pub data_start: u64,
    /// Absolute end offset (for unknown-size clusters, where the next top-level element starts).
    pub end: u64,
    /// Cluster `Timestamp` in ticks.
    pub timestamp: u64,
}

/// One `ChapterDisplay`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ChapterDisplay {
    /// `ChapString`: the chapter title text.
    pub string: String,
    /// `ChapLanguage` codes (Matroska language codes).
    pub languages: Vec<String>,
    /// `ChapLanguageBCP47` tags.
    pub languages_bcp47: Vec<String>,
    /// `ChapCountry` codes.
    pub countries: Vec<String>,
}

/// `ChapterAtom` (possibly nested).
#[derive(Clone, Debug, PartialEq)]
pub struct Chapter {
    /// `ChapterUID`.
    pub uid: u64,
    /// `ChapterStringUID`, if present.
    pub string_uid: Option<String>,
    /// `ChapterTimeStart` in nanoseconds.
    pub start_ns: u64,
    /// `ChapterTimeEnd` in nanoseconds, if present.
    pub end_ns: Option<u64>,
    /// `ChapterFlagHidden`.
    pub hidden: bool,
    /// `ChapterFlagEnabled`.
    pub enabled: bool,
    /// The chapter's display strings, one per language.
    pub displays: Vec<ChapterDisplay>,
    /// Nested sub-chapters.
    pub children: Vec<Chapter>,
}

impl Chapter {
    /// First display string, if any.
    pub fn title(&self) -> Option<&str> {
        self.displays.first().map(|d| d.string.as_str())
    }
}

/// `EditionEntry`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Edition {
    /// `EditionUID`, if present.
    pub uid: Option<u64>,
    /// `EditionFlagHidden`.
    pub hidden: bool,
    /// `EditionFlagDefault`.
    pub default: bool,
    /// `EditionFlagOrdered`.
    pub ordered: bool,
    /// Top-level chapters of the edition.
    pub chapters: Vec<Chapter>,
}

/// `Targets` of a `Tag`. Empty UID lists mean "the whole segment".
#[derive(Clone, Debug, PartialEq)]
pub struct TagTargets {
    /// `TargetTypeValue` (default 50, the "album/movie" level).
    pub type_value: u64,
    /// `TargetType`: the name of the level, if present.
    pub type_name: Option<String>,
    /// `TagTrackUID` values the tag applies to.
    pub track_uids: Vec<u64>,
    /// `TagEditionUID` values the tag applies to.
    pub edition_uids: Vec<u64>,
    /// `TagChapterUID` values the tag applies to.
    pub chapter_uids: Vec<u64>,
    /// `TagAttachmentUID` values the tag applies to.
    pub attachment_uids: Vec<u64>,
}

impl Default for TagTargets {
    fn default() -> Self {
        Self {
            type_value: 50,
            type_name: None,
            track_uids: Vec::new(),
            edition_uids: Vec::new(),
            chapter_uids: Vec::new(),
            attachment_uids: Vec::new(),
        }
    }
}

/// `SimpleTag` (possibly nested).
#[derive(Clone, Debug, PartialEq)]
pub struct SimpleTag {
    /// `TagName`.
    pub name: String,
    /// `TagLanguage`.
    pub language: String,
    /// `TagDefault`.
    pub default: bool,
    /// `TagString` value, if the tag holds text.
    pub string: Option<String>,
    /// `TagBinary` value, if the tag holds bytes.
    pub binary: Option<Vec<u8>>,
    /// Nested simple tags.
    pub children: Vec<SimpleTag>,
}

/// `Tag`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tag {
    /// What the tag applies to.
    pub targets: TagTargets,
    /// The tag's `SimpleTag` entries.
    pub simple: Vec<SimpleTag>,
}

/// `AttachedFile` (listed only; the payload is located by `data_offset`/`data_size`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Attachment {
    /// `FileUID`.
    pub uid: u64,
    /// `FileName`.
    pub name: String,
    /// `FileMediaType`: the MIME type.
    pub media_type: String,
    /// `FileDescription`, if present.
    pub description: Option<String>,
    /// Absolute offset of the file data.
    pub data_offset: u64,
    /// Size of the file data in bytes.
    pub data_size: u64,
}

pub(crate) fn parse_info(d: &[u8]) -> SegmentInfo {
    let mut info = SegmentInfo::default();
    for e in Children::new(d) {
        match e.id {
            TIMESTAMP_SCALE => {
                if let Some(v) = uint(e.data)
                    && v > 0
                    && v <= MAX_TIMESTAMP_SCALE
                {
                    info.timestamp_scale = v;
                }
            }
            DURATION => info.duration = Some(float(e.data)).filter(|v| v.is_finite() && *v >= 0.0),
            TITLE => info.title = Some(string(e.data)),
            MUXING_APP => info.muxing_app = string(e.data),
            WRITING_APP => info.writing_app = string(e.data),
            DATE_UTC => info.date_utc = int(e.data).or(info.date_utc),
            SEGMENT_UUID => info.segment_uuid = e.data.try_into().ok(),
            _ => {}
        }
    }
    info
}

pub(crate) fn parse_seekhead(d: &[u8]) -> Vec<SeekEntry> {
    let mut out = Vec::new();
    for s in Children::new(d).filter(|e| e.id == SEEK) {
        let (mut id, mut pos) = (None, None);
        for e in Children::new(s.data) {
            match e.id {
                SEEK_ID => id = uint(e.data).map(|v| v as u32).or(id),
                SEEK_POSITION => pos = uint(e.data).or(pos),
                _ => {}
            }
        }
        if let (Some(id), Some(position)) = (id, pos) {
            out.push(SeekEntry { id, position });
        }
    }
    out
}

pub(crate) fn parse_cues(d: &[u8], out: &mut Vec<CuePoint>) {
    for cp in Children::new(d).filter(|e| e.id == CUE_POINT) {
        let mut time = None;
        let mut positions = Vec::new();
        for e in Children::new(cp.data) {
            match e.id {
                CUE_TIME => time = uint(e.data).or(time),
                CUE_TRACK_POSITIONS => {
                    let mut p = CuePosition { track: 0, cluster_position: u64::MAX, relative_position: None, block_number: None, duration: None };
                    for c in Children::new(e.data) {
                        match c.id {
                            CUE_TRACK => p.track = uint(c.data).unwrap_or(p.track),
                            CUE_CLUSTER_POSITION => p.cluster_position = uint(c.data).unwrap_or(p.cluster_position),
                            CUE_RELATIVE_POSITION => p.relative_position = uint(c.data).or(p.relative_position),
                            CUE_BLOCK_NUMBER => p.block_number = uint(c.data).or(p.block_number),
                            CUE_DURATION => p.duration = uint(c.data).or(p.duration),
                            _ => {}
                        }
                    }
                    if p.track != 0 && p.cluster_position != u64::MAX {
                        positions.push(p);
                    }
                }
                _ => {}
            }
        }
        if let Some(time) = time
            && !positions.is_empty()
        {
            out.push(CuePoint { time, positions });
        }
    }
}

fn parse_chapter(d: &[u8], depth: usize) -> Chapter {
    let mut c =
        Chapter { uid: 0, string_uid: None, start_ns: 0, end_ns: None, hidden: false, enabled: true, displays: Vec::new(), children: Vec::new() };
    for e in Children::new(d) {
        match e.id {
            CHAPTER_UID => c.uid = uint(e.data).unwrap_or(c.uid),
            CHAPTER_STRING_UID => c.string_uid = Some(string(e.data)),
            CHAPTER_TIME_START => c.start_ns = uint(e.data).unwrap_or(c.start_ns),
            CHAPTER_TIME_END => c.end_ns = uint(e.data).or(c.end_ns),
            CHAPTER_FLAG_HIDDEN => c.hidden = uint(e.data).map(|v| v != 0).unwrap_or(c.hidden),
            CHAPTER_FLAG_ENABLED => c.enabled = uint(e.data).map(|v| v != 0).unwrap_or(c.enabled),
            CHAPTER_DISPLAY => {
                let mut disp = ChapterDisplay::default();
                for x in Children::new(e.data) {
                    match x.id {
                        CHAP_STRING => disp.string = string(x.data),
                        CHAP_LANGUAGE => disp.languages.push(string(x.data)),
                        CHAP_LANGUAGE_BCP47 => disp.languages_bcp47.push(string(x.data)),
                        CHAP_COUNTRY => disp.countries.push(string(x.data)),
                        _ => {}
                    }
                }
                if disp.languages.is_empty() {
                    disp.languages.push("eng".into());
                }
                c.displays.push(disp);
            }
            CHAPTER_ATOM if depth < MAX_META_DEPTH => c.children.push(parse_chapter(e.data, depth + 1)),
            _ => {}
        }
    }
    c
}

pub(crate) fn parse_chapters(d: &[u8], out: &mut Vec<Edition>) {
    for ed in Children::new(d).filter(|e| e.id == EDITION_ENTRY) {
        let mut edition = Edition::default();
        for e in Children::new(ed.data) {
            match e.id {
                EDITION_UID => edition.uid = uint(e.data).or(edition.uid),
                EDITION_FLAG_HIDDEN => edition.hidden = uint(e.data).map(|v| v != 0).unwrap_or(edition.hidden),
                EDITION_FLAG_DEFAULT => edition.default = uint(e.data).map(|v| v != 0).unwrap_or(edition.default),
                EDITION_FLAG_ORDERED => edition.ordered = uint(e.data).map(|v| v != 0).unwrap_or(edition.ordered),
                CHAPTER_ATOM => edition.chapters.push(parse_chapter(e.data, 0)),
                _ => {}
            }
        }
        out.push(edition);
    }
}

fn parse_simple_tag(d: &[u8], depth: usize) -> SimpleTag {
    let mut t = SimpleTag { name: String::new(), language: "und".into(), default: true, string: None, binary: None, children: Vec::new() };
    for e in Children::new(d) {
        match e.id {
            TAG_NAME => t.name = string(e.data),
            TAG_LANGUAGE => t.language = string(e.data),
            TAG_DEFAULT => t.default = uint(e.data).map(|v| v != 0).unwrap_or(t.default),
            TAG_STRING => t.string = Some(string(e.data)),
            TAG_BINARY => t.binary = Some(e.data.to_vec()),
            SIMPLE_TAG if depth < MAX_META_DEPTH => t.children.push(parse_simple_tag(e.data, depth + 1)),
            _ => {}
        }
    }
    t
}

pub(crate) fn parse_tags(d: &[u8], out: &mut Vec<Tag>) {
    for tg in Children::new(d).filter(|e| e.id == TAG) {
        let mut tag = Tag::default();
        for e in Children::new(tg.data) {
            match e.id {
                TARGETS => {
                    for x in Children::new(e.data) {
                        match x.id {
                            TARGET_TYPE_VALUE => tag.targets.type_value = uint(x.data).unwrap_or(tag.targets.type_value),
                            TARGET_TYPE => tag.targets.type_name = Some(string(x.data)),
                            // an over-long UID states no value: extend adds nothing for None, as if the element were absent
                            TAG_TRACK_UID => tag.targets.track_uids.extend(uint(x.data)),
                            TAG_EDITION_UID => tag.targets.edition_uids.extend(uint(x.data)),
                            TAG_CHAPTER_UID => tag.targets.chapter_uids.extend(uint(x.data)),
                            TAG_ATTACHMENT_UID => tag.targets.attachment_uids.extend(uint(x.data)),
                            _ => {}
                        }
                    }
                }
                SIMPLE_TAG => tag.simple.push(parse_simple_tag(e.data, 0)),
                _ => {}
            }
        }
        out.push(tag);
    }
}

fn parse_color(d: &[u8]) -> Color {
    let mut c = Color::default();
    for e in Children::new(d) {
        match e.id {
            MATRIX_COEFFICIENTS => c.matrix_coefficients = uint(e.data).or(c.matrix_coefficients),
            BITS_PER_CHANNEL => c.bits_per_channel = uint(e.data).or(c.bits_per_channel),
            CHROMA_SUBSAMPLING_HORZ => c.chroma_subsampling_horz = uint(e.data).or(c.chroma_subsampling_horz),
            CHROMA_SUBSAMPLING_VERT => c.chroma_subsampling_vert = uint(e.data).or(c.chroma_subsampling_vert),
            CB_SUBSAMPLING_HORZ => c.cb_subsampling_horz = uint(e.data).or(c.cb_subsampling_horz),
            CB_SUBSAMPLING_VERT => c.cb_subsampling_vert = uint(e.data).or(c.cb_subsampling_vert),
            CHROMA_SITING_HORZ => c.chroma_siting_horz = uint(e.data).or(c.chroma_siting_horz),
            CHROMA_SITING_VERT => c.chroma_siting_vert = uint(e.data).or(c.chroma_siting_vert),
            RANGE => c.range = uint(e.data).or(c.range),
            TRANSFER_CHARACTERISTICS => c.transfer_characteristics = uint(e.data).or(c.transfer_characteristics),
            PRIMARIES => c.primaries = uint(e.data).or(c.primaries),
            MAX_CLL => c.max_cll = uint(e.data).or(c.max_cll),
            MAX_FALL => c.max_fall = uint(e.data).or(c.max_fall),
            MASTERING_METADATA => {
                let mut m = MasteringMetadata::default();
                for x in Children::new(e.data) {
                    let f = float(x.data);
                    match x.id {
                        PRIMARY_R_X => m.primaries[0].0 = f,
                        PRIMARY_R_Y => m.primaries[0].1 = f,
                        PRIMARY_G_X => m.primaries[1].0 = f,
                        PRIMARY_G_Y => m.primaries[1].1 = f,
                        PRIMARY_B_X => m.primaries[2].0 = f,
                        PRIMARY_B_Y => m.primaries[2].1 = f,
                        WHITE_POINT_X => m.white_point.0 = f,
                        WHITE_POINT_Y => m.white_point.1 = f,
                        LUMINANCE_MAX => m.luminance_max = f,
                        LUMINANCE_MIN => m.luminance_min = f,
                        _ => {}
                    }
                }
                c.mastering = Some(m);
            }
            _ => {}
        }
    }
    c
}

fn parse_video(d: &[u8]) -> VideoInfo {
    let mut v = VideoInfo::default();
    for e in Children::new(d) {
        match e.id {
            PIXEL_WIDTH => v.pixel_width = uint(e.data).map(|u| u as u32).unwrap_or(v.pixel_width),
            PIXEL_HEIGHT => v.pixel_height = uint(e.data).map(|u| u as u32).unwrap_or(v.pixel_height),
            DISPLAY_WIDTH => v.display_width = uint(e.data).map(|u| u as u32).or(v.display_width),
            DISPLAY_HEIGHT => v.display_height = uint(e.data).map(|u| u as u32).or(v.display_height),
            DISPLAY_UNIT => v.display_unit = uint(e.data).unwrap_or(v.display_unit),
            PIXEL_CROP_TOP => v.crop.0 = uint(e.data).map(|u| u as u32).unwrap_or(v.crop.0),
            PIXEL_CROP_BOTTOM => v.crop.1 = uint(e.data).map(|u| u as u32).unwrap_or(v.crop.1),
            PIXEL_CROP_LEFT => v.crop.2 = uint(e.data).map(|u| u as u32).unwrap_or(v.crop.2),
            PIXEL_CROP_RIGHT => v.crop.3 = uint(e.data).map(|u| u as u32).unwrap_or(v.crop.3),
            FLAG_INTERLACED => v.flag_interlaced = uint(e.data).unwrap_or(v.flag_interlaced),
            FIELD_ORDER => v.field_order = uint(e.data).or(v.field_order),
            STEREO_MODE => v.stereo_mode = uint(e.data).or(v.stereo_mode),
            ALPHA_MODE => v.alpha_mode = uint(e.data).unwrap_or(v.alpha_mode),
            COLOUR_SPACE => v.color_space = e.data.try_into().ok(),
            COLOUR => v.color = Some(parse_color(e.data)),
            PROJECTION => {
                let mut p = Projection::default();
                for x in Children::new(e.data) {
                    match x.id {
                        PROJECTION_TYPE => p.projection_type = uint(x.data).unwrap_or(p.projection_type),
                        PROJECTION_POSE_YAW => p.yaw = float(x.data),
                        PROJECTION_POSE_PITCH => p.pitch = float(x.data),
                        PROJECTION_POSE_ROLL => p.roll = float(x.data),
                        _ => {}
                    }
                }
                v.projection = Some(p);
            }
            _ => {}
        }
    }
    v
}

fn parse_audio(d: &[u8]) -> AudioInfo {
    let mut a = AudioInfo::default();
    for e in Children::new(d) {
        match e.id {
            SAMPLING_FREQUENCY => a.sampling_frequency = float(e.data),
            OUTPUT_SAMPLING_FREQUENCY => a.output_sampling_frequency = Some(float(e.data)),
            CHANNELS => a.channels = uint(e.data).unwrap_or(a.channels),
            BIT_DEPTH => a.bit_depth = uint(e.data).or(a.bit_depth),
            _ => {}
        }
    }
    a
}

fn parse_encodings(d: &[u8]) -> Vec<ContentEncoding> {
    if Children::new(d).filter(|e| e.id == CONTENT_ENCODING).nth(MAX_CONTENT_ENCODINGS).is_some() {
        return vec![ContentEncoding::Compression { algo: u64::MAX, settings: Vec::new(), scope: 1 }];
    }
    let mut list: Vec<(u64, ContentEncoding)> = Vec::new();
    for ce in Children::new(d).filter(|e| e.id == CONTENT_ENCODING) {
        let (mut order, mut scope, mut ty) = (0u64, 1u64, 0u64);
        let mut comp: Option<(u64, Vec<u8>)> = None;
        for e in Children::new(ce.data) {
            match e.id {
                CONTENT_ENCODING_ORDER => order = uint(e.data).unwrap_or(order),
                CONTENT_ENCODING_SCOPE => scope = uint(e.data).unwrap_or(scope),
                CONTENT_ENCODING_TYPE => ty = uint(e.data).unwrap_or(ty),
                CONTENT_COMPRESSION => {
                    let (mut algo, mut settings) = (0u64, Vec::new());
                    for x in Children::new(e.data) {
                        match x.id {
                            CONTENT_COMP_ALGO => algo = uint(x.data).unwrap_or(algo),
                            CONTENT_COMP_SETTINGS => settings = x.data.to_vec(),
                            _ => {}
                        }
                    }
                    comp = Some((algo, settings));
                }
                _ => {}
            }
        }
        let enc = if ty == 1 {
            ContentEncoding::Encryption { scope }
        } else {
            let (algo, settings) = comp.unwrap_or((0, Vec::new()));
            if algo == 3 && settings.len() <= MAX_STRIPPED_HEADER {
                ContentEncoding::HeaderStripping { bytes: settings, scope }
            } else {
                ContentEncoding::Compression { algo, settings, scope }
            }
        };
        list.push((order, enc));
    }
    // highest order is applied last on muxing → first to undo; keep decode order
    list.sort_by_key(|e| std::cmp::Reverse(e.0));
    list.into_iter().map(|e| e.1).collect()
}

pub(crate) fn parse_tracks(d: &[u8], timestamp_scale: u64) -> Vec<Track> {
    let g = gcd(timestamp_scale, 1_000_000_000);
    let timebase = (timestamp_scale / g, 1_000_000_000 / g);
    let mut out = Vec::new();
    for te in Children::new(d).filter(|e| e.id == TRACK_ENTRY) {
        let mut t = Track {
            number: 0,
            uid: 0,
            kind: TrackKind::Other(0),
            enabled: true,
            default: true,
            forced: false,
            hearing_impaired: false,
            lacing: true,
            default_duration_ns: None,
            name: String::new(),
            language: "eng".into(),
            language_bcp47: None,
            codec_id: String::new(),
            codec_private: Vec::new(),
            codec_name: String::new(),
            codec: crate::matroska::Codec::Other(String::new()),
            codec_delay_ns: 0,
            seek_pre_roll_ns: 0,
            video: None,
            audio: None,
            encodings: Vec::new(),
            dolby_vision: None,
            timebase,
            samples: Vec::new(),
            sync: Vec::new(),
            padding: Vec::new(),
        };
        for e in Children::new(te.data) {
            match e.id {
                TRACK_NUMBER => t.number = uint(e.data).unwrap_or(t.number),
                TRACK_UID => t.uid = uint(e.data).unwrap_or(t.uid),
                TRACK_TYPE => t.kind = uint(e.data).map(TrackKind::from_type).unwrap_or(t.kind),
                FLAG_ENABLED => t.enabled = uint(e.data).map(|v| v != 0).unwrap_or(t.enabled),
                FLAG_DEFAULT => t.default = uint(e.data).map(|v| v != 0).unwrap_or(t.default),
                FLAG_FORCED => t.forced = uint(e.data).map(|v| v != 0).unwrap_or(t.forced),
                FLAG_HEARING_IMPAIRED => t.hearing_impaired = uint(e.data).map(|v| v != 0).unwrap_or(t.hearing_impaired),
                FLAG_LACING => t.lacing = uint(e.data).map(|v| v != 0).unwrap_or(t.lacing),
                DEFAULT_DURATION => {
                    if let Some(v) = uint(e.data) {
                        t.default_duration_ns = Some(v).filter(|&v| v > 0);
                    }
                }
                NAME => t.name = string(e.data),
                LANGUAGE => t.language = string(e.data),
                LANGUAGE_BCP47 => t.language_bcp47 = Some(string(e.data)),
                CODEC_ID => t.codec_id = string(e.data),
                CODEC_PRIVATE => t.codec_private = e.data.to_vec(),
                CODEC_NAME => t.codec_name = string(e.data),
                CODEC_DELAY => t.codec_delay_ns = uint(e.data).unwrap_or(t.codec_delay_ns),
                SEEK_PRE_ROLL => t.seek_pre_roll_ns = uint(e.data).unwrap_or(t.seek_pre_roll_ns),
                VIDEO => t.video = Some(parse_video(e.data)),
                AUDIO => t.audio = Some(parse_audio(e.data)),
                CONTENT_ENCODINGS => t.encodings = parse_encodings(e.data),
                _ => {}
            }
        }
        if t.number == 0 {
            continue;
        }
        if t.kind == TrackKind::Audio && t.audio.is_none() {
            t.audio = Some(AudioInfo::default());
        }
        // After the whole entry: a mapping may come before `TrackType`.
        if t.kind == TrackKind::Video {
            t.dolby_vision = parse_dolby_vision(te);
        }
        // CodecPrivate may itself be header-stripped (scope bit 2 = private data)
        // Prepends in list order, built in one pass: a hostile entry can list millions.
        let mut prefix = Vec::new();
        for enc in t.encodings.iter().rev() {
            if let ContentEncoding::HeaderStripping { bytes, scope } = enc
                && scope & 2 != 0
            {
                prefix.extend_from_slice(bytes);
            }
        }
        if !prefix.is_empty() {
            prefix.extend_from_slice(&t.codec_private);
            t.codec_private = prefix;
        }
        t.codec = map_codec(&t.codec_id, &t.codec_private, t.audio.as_ref());
        out.push(t);
    }
    out
}

#[cfg(test)]
mod metadata_depth_tests {
    use super::*;
    use crate::matroska::mux::{el, el_uint};

    fn track_with_private(private: &[u8], strips: &[(&[u8], u64)]) -> Track {
        let mut encs = Vec::new();
        for &(bytes, scope) in strips {
            let mut comp = Vec::new();
            el_uint(&mut comp, CONTENT_COMP_ALGO, 3);
            el(&mut comp, CONTENT_COMP_SETTINGS, bytes);
            let mut enc = Vec::new();
            el_uint(&mut enc, CONTENT_ENCODING_SCOPE, scope);
            el(&mut enc, CONTENT_COMPRESSION, &comp);
            el(&mut encs, CONTENT_ENCODING, &enc);
        }
        let mut te = Vec::new();
        el_uint(&mut te, TRACK_NUMBER, 1);
        el(&mut te, CODEC_ID, b"V_TEST");
        el(&mut te, CODEC_PRIVATE, private);
        el(&mut te, CONTENT_ENCODINGS, &encs);
        let mut tracks = Vec::new();
        el(&mut tracks, TRACK_ENTRY, &te);
        let mut parsed = parse_tracks(&tracks, 1_000_000);
        assert_eq!(parsed.len(), 1);
        parsed.remove(0)
    }

    #[test]
    fn codec_private_stripped_headers_are_restored_in_reverse_order() {
        let strips: [(&[u8], u64); 4] = [(b"first", 2), (b"", 2), (b"second", 2), (b"frame", 1)];
        assert_eq!(track_with_private(b"private", &strips).codec_private, b"secondfirstprivate");
        assert_eq!(track_with_private(b"private", &[(b"frame", 1)]).codec_private, b"private");
    }
}
