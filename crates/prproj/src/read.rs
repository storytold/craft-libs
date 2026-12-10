//! The reader: bounded gzip or plain project XML into a [`Document`].
//!
//! Based on the author's [MIT-licensed][python-license] LLM Video Editor
//! [`premiere.py`][python-parser] and user-owned XML structure. Contributor fidelity mappings and
//! the FilmCraft pull requests they came from are listed in `docs/prproj-format.md` and this
//! crate's README. No Adobe application code, proprietary documentation or assets were consulted
//! or copied. Unsupported features are reported, not dropped silently.
//!
//! [python-parser]: https://github.com/willluecke/llm-video-editor/blob/1539ae2be12c0a783df86182dffb08dabef25ba1/src/video_pipeline/premiere.py
//! [python-license]: https://github.com/willluecke/llm-video-editor/blob/1539ae2be12c0a783df86182dffb08dabef25ba1/LICENSE

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;

use base64::Engine as _;
use craft_timeline::report::{Level, Report};
use craft_timeline::time::{FrameRate, TICKS_PER_SECOND, Tick};
use roxmltree::Node;
use serde::{Deserialize, Serialize};

use crate::{Error, Result};
use xml::{child, child_text};

/// The largest plain or gzip-expanded project XML accepted (512 MiB).
pub const MAX_DOCUMENT_BYTES: usize = 512 * 1024 * 1024;
/// Most caption and Source Text one read keeps, in bytes, counting each reference's copy. Many
/// small references can share one large payload, so this is not bounded by the document's size.
const MAX_RETAINED_TEXT: usize = 64 * 1024 * 1024;
const MAX_COMPRESSED_BYTES: usize = 64 * 1024 * 1024;
const MAX_NODES: u32 = 16_000_000;
const MAX_TRACKS: usize = 256;
const MAX_SEQUENCES: usize = 256;
/// The widest or tallest sequence frame accepted, in pixels.
pub const MAX_FRAME_SIDE: u32 = 32_768;
/// The most pixels a sequence frame may have (16,384 × 16,384).
pub const MAX_FRAME_PIXELS: u64 = 268_435_456;

mod audio;
mod color;
mod items;
mod markers;
mod motion;
mod xml;

pub use audio::level_db;

/// What [`read`] found in a project.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Document {
    /// Every top-level sequence, in document order.
    pub sequences: Vec<Sequence>,
    /// Resolved media path → its project-relative `RelativePath`, resolved against the project
    /// folder: the fallback for a stored absolute path that is missing on this computer.
    #[serde(default)]
    pub relative_media: BTreeMap<String, String>,
    /// Resolved media path → the path the project saved for it, when they differ (a relative
    /// path, or one saved on the other system family and replaced by its `RelativePath`). A
    /// resolved path that objects saved in more than one spelling (the unchanged one included) has
    /// none.
    #[serde(default)]
    pub saved_media: BTreeMap<String, String>,
    /// The project panel's bins, parents before children; smart/search bins are not included.
    #[serde(default)]
    pub bins: Vec<SourceBin>,
    /// Project panel items: sequences, media, subclips and adjustment layers, in panel order.
    #[serde(default)]
    pub items: Vec<ProjectEntry>,
}
/// A project panel bin; `parent` indexes [`Document::bins`] (none: the root bin).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SourceBin {
    /// The bin's name (`Bin` when it has none).
    pub name: String,
    /// The bin holding it, indexing [`Document::bins`]; none for the root bin.
    pub parent: Option<usize>,
}
/// A project panel item: a master clip's source and, for a subclip, its range of that media.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ProjectEntry {
    /// The master clip's name, else the panel item's.
    pub name: String,
    /// Its bin, indexing [`Document::bins`] (none: the root bin).
    #[serde(default)]
    pub bin: Option<usize>,
    /// The resolved path of its media file.
    pub media_path: Option<String>,
    /// Generated media, in place of a media file.
    #[serde(default)]
    pub synthetic: Option<SyntheticMedia>,
    /// A sequence's ObjectUID.
    #[serde(default)]
    pub nested_sequence: Option<String>,
    /// An adjustment layer's `MasterClip` ObjectUID.
    #[serde(default)]
    pub adjustment_layer: Option<String>,
    /// An adjustment layer's or generated media's clip out point: how long its project item lasts.
    #[serde(default)]
    pub duration: Option<Tick>,
    /// Whether the master clip's media source is video (otherwise audio).
    pub video: bool,
    /// A subclip's range of its media.
    #[serde(default)]
    pub subclip: Option<SubclipRange>,
    /// Media only: its master clip's markers, when no kept timeline item took them first.
    #[serde(default)]
    pub markers: Vec<Marker>,
}
/// A subclip's media ticks; `hard` is Restrict Trims To Subclip Boundaries (`BoundariesAreHard`).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SubclipRange {
    /// The first media tick (`StartBoundary`).
    pub start: Tick,
    /// The media tick it ends before (`EndBoundary`).
    pub end: Tick,
    /// Restrict Trims To Subclip Boundaries.
    pub hard: bool,
}
/// A sequence: its frame, rates, work area, markers and tracks.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Sequence {
    /// Its ObjectUID, by which nested clips of it refer to it.
    pub object_uid: String,
    /// Its name (`Name`).
    pub name: String,
    /// Frame width: the video track group's `FrameRect`, else the preview width, else 1920.
    pub width: u32,
    /// Frame height: the video track group's `FrameRect`, else the preview height, else 1080.
    pub height: u32,
    /// The video track group's frame rate; none when no group states one.
    #[serde(default)]
    pub frame_rate: Option<FrameRate>,
    /// The audio track group's sample rate; none when no group states one.
    #[serde(default)]
    pub sample_rate: Option<u32>,
    /// The work area's out point (`MZ.WorkOutPoint`); zero when unset.
    pub work_out: Tick,
    /// Sequence markers, by start.
    #[serde(default)]
    pub markers: Vec<Marker>,
    /// Video, audio and caption tracks, in track group order.
    pub tracks: Vec<Track>,
}
/// A video, audio or caption track and its clips.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Track {
    /// `video`, `audio` or `caption`.
    pub kind: String,
    /// Its place among the sequence's tracks of its kind (`ClipTrack/Track/Index`).
    pub index: usize,
    /// Muted (`IsMuted`) or, for an audio track, muted on its mixer fader.
    pub muted: bool,
    /// The stored track name; absent for tracks keeping Premiere's default name.
    #[serde(default)]
    pub name: Option<String>,
    /// Locked (`IsLocked`).
    #[serde(default)]
    pub locked: bool,
    /// Its clips, in document order.
    pub items: Vec<Item>,
}
/// A timeline clip or caption: its source, timing, controls and transitions.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Item {
    /// Its ObjectID.
    pub object_id: String,
    /// The ObjectID of its link group: clips of one group are linked.
    #[serde(default)]
    pub link: Option<String>,
    /// Intrinsic audio controls, by `effect.param` (`volume.level`, `channel_volume.left`...).
    #[serde(default)]
    pub audio: BTreeMap<String, Param>,
    /// Its Lumetri colour components, when it is a video clip, in chain order.
    #[serde(default)]
    pub color: Vec<ColorComponent>,
    /// A graphic (text or shape layers, or a generated graphic canvas) rather than media.
    #[serde(default)]
    pub graphic: bool,
    /// Clip > Enable turned off (`ClipTrackItem/IsMuted`).
    #[serde(default)]
    pub disabled: bool,
    /// Its name: the subclip's `Name`, else the item's element name.
    pub label: String,
    /// Timeline start, in ticks.
    pub start: Tick,
    /// Timeline end, in ticks (exclusive).
    pub end: Tick,
    /// Media in point, in ticks; a clip slipped before the media's start starts at zero.
    pub source_in: Tick,
    /// Media out point, in ticks; the in point plus the timeline duration when not stored.
    pub source_out: Tick,
    /// Playback speed (`PlaybackSpeed`; 1 when not stored).
    pub speed: f64,
    /// The resolved path of its media file; none for generated media, adjustment layers, nests,
    /// graphics and unresolved sources.
    pub media_path: Option<String>,
    /// Media Premiere generates itself (black video, colour matte...), in place of a file path.
    #[serde(default)]
    pub synthetic: Option<SyntheticMedia>,
    /// The `MasterClip` ObjectUID of an adjustment layer (`IsAdjustmentLayer`).
    #[serde(default)]
    pub adjustment_layer: Option<String>,
    /// Markers of the source media's master clip, on the first kept timeline item that uses it.
    #[serde(default)]
    pub media_markers: Vec<Marker>,
    /// The ObjectUID of the sequence it plays, for a nested sequence.
    pub nested_sequence: Option<String>,
    /// Static text: a caption's, or a text layer's Source Text.
    pub text: Option<String>,
    /// Its stored `ESP.Tag` text.
    pub audio_category: Option<String>,
    /// The display name (else match name) of every component on the clip, in chain order.
    pub effects: Vec<String>,
    /// Static Motion values by control: `Position` (`x:y`, normalised), `Scale`, `Rotation`.
    pub motion: BTreeMap<String, String>,
    /// Animated Motion controls, with their source-time keyframes.
    #[serde(default)]
    pub motion_keys: BTreeMap<String, Param>,
    /// Its static Opacity in percent, 0 to 100; none when the clip has no Opacity component or
    /// the value is animated, unreadable or out of range (reported).
    #[serde(default)]
    pub opacity: Option<f64>,
    /// Its stored blend mode number, which [`blend_mode_name`] names when it is known; none when
    /// the clip has no Opacity component or the value is animated or unreadable (reported).
    #[serde(default)]
    pub blend_mode: Option<u32>,
    /// Its head and tail transitions.
    pub transitions: Vec<SourceTransition>,
}

/// A control's value and its keyframes, in source ticks.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Param {
    /// The static value: `CurrentValue`, else the value of the first keyframe record.
    pub value: Value,
    /// Keyframes by time; empty when the control is not animated.
    #[serde(default)]
    pub keyframes: Vec<Keyframe>,
}
impl Param {
    /// A static control.
    pub fn new(value: Value) -> Self {
        Self { value, keyframes: Vec::new() }
    }
    /// The control with every point value (the value and each keyframe's) multiplied by `width`
    /// and `height`: Motion stores Position normalised to the sequence frame.
    #[must_use]
    pub fn in_pixels(mut self, width: u32, height: u32) -> Self {
        let scale = |v: &mut Value| {
            if let Value::Point { x, y } = v {
                *x *= f64::from(width);
                *y *= f64::from(height);
            }
        };
        scale(&mut self.value);
        for k in &mut self.keyframes {
            scale(&mut k.value);
        }
        self
    }
}
/// A control value.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Value {
    /// A number in the control's own unit.
    Float(f64),
    /// A point (Motion's Position: normalised to the frame).
    Point {
        /// Horizontal.
        x: f64,
        /// Vertical.
        y: f64,
    },
    /// A switch.
    Bool(bool),
}
impl Value {
    /// The number, for [`Value::Float`].
    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Value::Float(v) => Some(*v),
            _ => None,
        }
    }
}
/// A keyframe: a source time and a value, held until the next keyframe or eased linearly to it.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Keyframe {
    /// Its time, in source ticks.
    pub time: Tick,
    /// Its value.
    pub value: Value,
    /// Held to the next keyframe (`DiscontinuousInterpolate`) rather than linear.
    #[serde(default)]
    pub hold: bool,
}
/// A Lumetri colour component: its stored scalar controls by name, read by stable `ParameterID`.
/// Curves, wheels, LUTs and HSL data are reported, not read. Values are as stored, not clamped.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ColorComponent {
    /// Not bypassed (`Bypass`).
    pub enabled: bool,
    /// Its controls, by name (`exposure`, `temperature`, `basic_on`...).
    pub params: BTreeMap<String, Param>,
}
/// A sequence or master clip marker (a `DVAMarker` record).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Marker {
    /// Its start, in ticks: sequence time, or media time for a master clip's marker.
    pub start: Tick,
    /// Its length; zero for a point marker.
    pub duration: Tick,
    /// `mName`.
    pub name: String,
    /// `mComment`.
    pub comment: String,
    /// `mType`.
    pub kind: MarkerKind,
    /// Its cue-point colour as red, green, blue; none when the record stores none.
    #[serde(default)]
    pub color: Option<[u8; 3]>,
    /// `mLocation`, trimmed; empty when absent, over 8,192 bytes or holding control characters.
    #[serde(default)]
    pub url: String,
}
/// What a marker is for (`mType`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum MarkerKind {
    /// A comment (also any type the reader does not know).
    #[default]
    Comment,
    /// A chapter.
    Chapter,
    /// A segmentation marker.
    Segmentation,
    /// A web link.
    WebLink,
    /// A Flash cue point.
    FlashCue,
}

/// Generated media: the four-character code Premiere stores as its file path (`BLAK` is stored
/// as 1112293707), and the `Media` object it belongs to. Titles are UI-language text.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SyntheticMedia {
    /// The four-character code (`BLAK`, `COLR`, `BARS`, `TRNV`, `LEAD`...).
    pub code: String,
    /// The `Media` object's ObjectUID, else its ObjectID: one project item per object.
    pub media: String,
}
/// A transition at a clip's head or tail.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SourceTransition {
    /// Its ObjectID, which the clips on both sides of a cut share; empty in older trees.
    #[serde(default)]
    pub object_id: String,
    /// A transition track item's timeline start; none for a legacy clip-edge fade.
    #[serde(default)]
    pub start: Option<Tick>,
    /// A transition track item's timeline end; none for a legacy clip-edge fade.
    #[serde(default)]
    pub end: Option<Tick>,
    /// At the clip's head (otherwise its tail).
    pub head: bool,
    /// Its `DisplayName`.
    pub name: String,
    /// End minus start: a legacy fade's length.
    pub duration: Tick,
}

/// Add a warning; diagnostics are capped independently of the graph's size.
fn warning(report: &mut Report, message: impl Into<String>) {
    limited_report(report, Level::Warning, message.into());
}
/// Add a diagnostic at `level`; past 1,024 entries, one notice stands for the rest.
fn limited_report(report: &mut Report, level: Level, message: String) {
    if report.entries.len() < 1024 {
        report.push(level, message);
    } else if report.entries.len() == 1024 {
        report.warn("further diagnostics omitted after 1,024");
    }
}
/// Charge a visit of `node` to the work budget: its node count plus one unit per 64 bytes. Running
/// out is an error, so repeated references cannot multiply the work without bound.
fn spend(work_left: &mut usize, node: Node<'_, '_>) -> Result<()> {
    *work_left = work_left
        .checked_sub(node.descendants().len().saturating_add(node.range().len() / 64))
        .ok_or_else(|| error("object graph traversal exceeds import work limit"))?;
    Ok(())
}

/// A Premiere parse error.
fn error(message: impl Into<String>) -> Error {
    Error::Parse { format: "Premiere", message: message.into() }
}
/// The first element named `name` at any depth below `n`, in document order.
fn descendant<'a, 'i>(n: Node<'a, 'i>, name: &str) -> Option<Node<'a, 'i>> {
    n.descendants().find(|c| c.is_element() && c.tag_name().name() == name)
}
/// The trimmed text of [`descendant`]; none when it holds no text.
fn value<'a>(n: Node<'a, '_>, name: &str) -> Option<Cow<'a, str>> {
    descendant(n, name).filter(|d| d.children().take_while(|c| !c.is_element()).any(|c| c.is_text())).map(xml::text)
}
/// A stored tick count, `fallback` when absent; refused outside `Tick::MIN..=Tick::MAX`.
fn signed_ticks(s: Option<&str>, fallback: Tick) -> Result<Tick> {
    let n: i64 = match s {
        Some(s) => s.parse().map_err(|_| error(format!("invalid integer tick {s}")))?,
        None => fallback.0,
    };
    if !(Tick::MIN.0..=Tick::MAX.0).contains(&n) {
        return Err(error("time outside supported tick bounds"));
    }
    Ok(Tick(n))
}
/// [`signed_ticks`], refusing a negative time.
fn ticks(s: Option<&str>, fallback: Tick) -> Result<Tick> {
    let tick = signed_ticks(s, fallback)?;
    if tick < Tick::ZERO {
        return Err(error("time outside supported nonnegative tick bounds"));
    }
    Ok(tick)
}

/// Width and height of a `FrameRect` (`left,top,right,bottom`).
fn frame_rect_size(rect: &str) -> Result<(u32, u32)> {
    // Exactly four fields, read without collecting however many a hostile value holds.
    let mut fields = rect.split(',');
    let mut v = [0i64; 4];
    for slot in &mut v {
        *slot = fields.next().and_then(|f| f.trim().parse().ok()).ok_or_else(|| error("invalid frame rectangle"))?;
    }
    if fields.next().is_some() {
        return Err(error("invalid frame rectangle"));
    }
    let [left, top, right, bottom] = v;
    let w = u32::try_from(right.checked_sub(left).ok_or_else(|| error("invalid frame rectangle"))?).map_err(|_| error("invalid frame rectangle"))?;
    let h = u32::try_from(bottom.checked_sub(top).ok_or_else(|| error("invalid frame rectangle"))?).map_err(|_| error("invalid frame rectangle"))?;
    Ok((w, h))
}
/// Refuse a frame narrower or shorter than one pixel, a side over [`MAX_FRAME_SIDE`], or more than
/// [`MAX_FRAME_PIXELS`] pixels.
fn frame_size(width: u32, height: u32) -> Result<()> {
    if width == 0 || height == 0 || width > MAX_FRAME_SIDE || height > MAX_FRAME_SIDE || u64::from(width) * u64::from(height) > MAX_FRAME_PIXELS {
        return Err(error(format!("frame size must be positive, at most {MAX_FRAME_SIDE} pixels per side and {MAX_FRAME_PIXELS} pixels total")));
    }
    Ok(())
}
/// A stored frame dimension; `default` when absent or zero.
fn dimension(s: Option<&str>, default: u32) -> Result<u32> {
    match s {
        None | Some("0") => Ok(default),
        Some(s) => s.parse().map_err(|_| error("invalid frame dimension")),
    }
}
/// The object in `map` that `n`'s `attr` (`ObjectRef` or `ObjectURef`) names.
fn referred<'a, 'i>(n: Option<Node<'a, 'i>>, map: &BTreeMap<&str, Node<'a, 'i>>, attr: &str) -> Option<Node<'a, 'i>> {
    map.get(n?.attribute(attr)?).copied()
}

/// A Lumetri color component.
fn is_color_component(n: Node) -> bool {
    matches!(child_text(n, "MatchName").or_else(|| child_text(n, "FilterMatchName")).as_deref(), Some("AE.ADBE Lumetri" | "ADBE Lumetri"))
}

/// The object `n` points to by `ObjectRef`, else by `ObjectURef`.
fn reference<'a, 'i>(n: Option<Node<'a, 'i>>, ids: &BTreeMap<&str, Node<'a, 'i>>, uids: &BTreeMap<&str, Node<'a, 'i>>) -> Option<Node<'a, 'i>> {
    referred(n, ids, "ObjectRef").or_else(|| referred(n, uids, "ObjectURef"))
}

/// Follow only the known two-edge source chain, never arbitrary references or display names.
fn source_target<'a, 'i>(
    clip: Option<Node<'a, 'i>>,
    ids: &BTreeMap<&str, Node<'a, 'i>>,
    uids: &BTreeMap<&str, Node<'a, 'i>>,
    work_left: &mut usize,
) -> Result<Option<Node<'a, 'i>>> {
    let Some(clip) = clip else { return Ok(None) };
    let clip = child(clip, "Clip").unwrap_or(clip);
    let Some(source) = reference(child(clip, "Source"), ids, uids) else { return Ok(None) };
    spend(work_left, source)?;
    let (container, target) = match source.tag_name().name() {
        "VideoMediaSource" | "AudioMediaSource" => ("MediaSource", "Media"),
        "VideoSequenceSource" | "AudioSequenceSource" => ("SequenceSource", "Sequence"),
        _ => return Ok(None),
    };
    let pointer = child(source, container).and_then(|n| child(n, target));
    let Some(node) = reference(pointer, ids, uids).filter(|n| n.has_tag_name(target)) else { return Ok(None) };
    spend(work_left, node)?;
    Ok(Some(node))
}

/// The stored absolute path, or the project-relative `RelativePath` when the absolute path was
/// saved on another system (a macOS project opened on Windows, or the reverse).
fn media_path(n: Node<'_, '_>, base_dir: Option<&str>) -> Option<String> {
    if synthetic_code(n).is_some() {
        return None;
    }
    let stored = stored_media_path(n).filter(|p| !p.is_empty())?;
    if let (Some(base), Some(relative)) = (base_dir, relative_media_path(n, base_dir))
        && foreign_absolute(&stored, base)
    {
        return Some(relative);
    }
    Some(craft_timeline::path::resolve_path(&stored, base_dir))
}

/// A `Media` object's saved path: `ActualMediaFilePath`, else `FilePath`. An empty
/// `ActualMediaFilePath` counts as absent.
fn stored_media_path<'a>(n: Node<'a, '_>) -> Option<Cow<'a, str>> {
    child_text(n, "ActualMediaFilePath").filter(|p| !p.is_empty()).or_else(|| child_text(n, "FilePath"))
}

/// The four-character code generated media stores as its decimal "file path", if it has one.
fn synthetic_code(n: Node<'_, '_>) -> Option<String> {
    let stored = stored_media_path(n)?;
    if stored.is_empty() || !stored.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let code = stored.parse::<u32>().ok()?.to_be_bytes();
    code.iter().all(u8::is_ascii_alphanumeric).then(|| code.iter().map(|&b| char::from(b)).collect())
}

/// A `Media` object's `RelativePath` resolved against the project folder; none without a folder or
/// a `RelativePath`, or when that path names a drive.
fn relative_media_path(n: Node<'_, '_>, base_dir: Option<&str>) -> Option<String> {
    let base = base_dir.filter(|b| !b.is_empty())?;
    // Premiere sometimes writes a path on another drive as `..\..\C:\...`: joining that to the
    // project folder names a place that never existed, so such a value is not used.
    let drive = |seg: &str| matches!(seg.as_bytes(), [letter, b':'] if letter.is_ascii_alphabetic());
    child_text(n, "RelativePath")
        .filter(|r| !r.is_empty() && !r.split(['/', '\\']).any(drive))
        .map(|r| craft_timeline::path::resolve_path(&r, Some(base)))
}

/// Whether `path` is an absolute path of the other system family than `base` (POSIX against a
/// Windows drive or share, or the reverse).
fn foreign_absolute(path: &str, base: &str) -> bool {
    // A share is `\\server\share` or, as the shared path resolver also reads it, `//server/share`.
    let windows = |p: &str| {
        matches!(p.as_bytes(), [drive, b':', b'\\' | b'/', ..] if drive.is_ascii_alphabetic()) || p.starts_with(r"\\") || p.starts_with("//")
    };
    let posix = |p: &str| p.starts_with('/') && !p.starts_with("//");
    (posix(path) && windows(base)) || (windows(path) && posix(base))
}

/// Stable identifiers observed in user-owned XML. Display names remain diagnostic text only.
fn motion_parameter(n: Node<'_, '_>) -> Option<&'static str> {
    match child_text(n, "ParameterID")?.as_ref() {
        "1" => Some("Position"),
        "2" => Some("Scale"),
        "5" => Some("Rotation"),
        _ => None,
    }
}

/// A parameter's static value: `CurrentValue`, else the value in its `StartKeyframe` record.
fn static_parameter_value<'a>(n: Node<'a, '_>) -> Option<Cow<'a, str>> {
    child_text(n, "CurrentValue").or_else(|| Some(Cow::Owned(child_text(n, "StartKeyframe")?.split(',').nth(1)?.trim().to_owned())))
}

/// The blend mode a clip's stored blend mode number (Opacity's `ParameterID` 3) stands for, for
/// the numbers that are known:
/// - 10 is Screen: an observation note records one user-owned clip that stores 10 and shows Screen.
/// - 0 (Normal) and 15 (Overlay) are inferred, not observed. Adobe's public help page "Blend mode
///   options" lists the modes in groups; numbering them from 0 and leaving one number unused
///   between groups puts Screen at 10, as observed, and the last mode at the parameter's stored
///   upper bound, 31.
///
/// Every other number is none: an app should leave such a clip at normal blending rather than
/// guess.
pub fn blend_mode_name(number: u32) -> Option<&'static str> {
    match number {
        0 => Some("Normal"),
        10 => Some("Screen"),
        15 => Some("Overlay"),
        _ => None,
    }
}

/// Premiere stores ticks per frame, not frames per second. Compare rational fps distances
/// exactly; common-rate numerators/denominators keep these i128 products within bounds even
/// for an i64::MAX input. This also snaps slightly rounded phone rates to the intended rate.
fn sequence_rate(value: &str) -> Result<FrameRate> {
    let ticks: i64 = value.trim().parse().map_err(|_| error("invalid sequence FrameRate ticks per frame"))?;
    if ticks <= 0 {
        return Err(error("sequence FrameRate ticks per frame must be positive"));
    }
    let distance = |rate: &FrameRate| (i128::from(TICKS_PER_SECOND) * i128::from(rate.den) - i128::from(ticks) * i128::from(rate.num)).abs();
    FrameRate::COMMON
        .into_iter()
        .min_by(|a, b| (distance(a) * i128::from(b.den)).cmp(&(distance(b) * i128::from(a.den))))
        .ok_or_else(|| error("no supported sequence frame rates"))
}

/// The text of a base64 caption block or Source Text payload: [`utf16_json_text`], else
/// [`prefixed_utf8_text`]. `Some("")` is a payload whose text is empty.
fn caption_text(encoded: &str) -> Option<String> {
    if encoded.len() > 1024 * 1024 {
        return None;
    }
    let bytes = base64::engine::general_purpose::STANDARD.decode(encoded.chars().filter(|c| !c.is_whitespace()).collect::<String>()).ok()?;
    utf16_json_text(&bytes).or_else(|| prefixed_utf8_text(&bytes))
}

/// Source Text that some saves store as a little-endian u64 byte count followed by UTF-16LE
/// JSON, with the displayed text at `mTextParam.mStyleSheet.mText`. This layout was reported from
/// a contributor's own project XML (storytold/filmcraft#4504), not from a format specification.
fn utf16_json_text(bytes: &[u8]) -> Option<String> {
    let len = usize::try_from(u64::from_le_bytes(bytes.get(..8)?.try_into().ok()?)).ok()?;
    let body = bytes.get(8..8usize.checked_add(len)?)?;
    if len % 2 != 0 || body.first() != Some(&b'{') {
        return None;
    }
    let units: Vec<u16> = body.as_chunks::<2>().0.iter().map(|&unit| u16::from_le_bytes(unit)).collect();
    let json = String::from_utf16(&units).ok()?;
    let value: serde_json::Value = serde_json::from_str(json.trim_end_matches('\0')).ok()?;
    Some(value.pointer("/mTextParam/mStyleSheet/mText")?.as_str()?.replace('\r', "\n"))
}

/// The Python reader's bounded, length-prefixed UTF-8 caption envelope heuristic.
fn prefixed_utf8_text(bytes: &[u8]) -> Option<String> {
    let mut found = None;
    for i in 0..bytes.len().saturating_sub(4) {
        let len = u32::from_le_bytes(bytes.get(i..i + 4)?.try_into().ok()?) as usize;
        if !(1..=2000).contains(&len) {
            continue;
        }
        let start = i + 4;
        // Premiere's prefix may count Unicode characters instead of UTF-8 bytes.
        let tail = bytes.get(start..)?;
        let end = tail.iter().position(|b| *b == 0).unwrap_or(tail.len());
        let Ok(text) = std::str::from_utf8(&tail[..end]) else { continue };
        if (text.len().abs_diff(len).min(text.chars().count().abs_diff(len)) <= 8)
            && text.chars().any(char::is_alphabetic)
            && text.chars().all(|c| !c.is_control() || "\r\n\t".contains(c))
        {
            found = Some(text.replace('\r', "\n"));
        }
    }
    found
}

/// The byte limit for gzip or plain input, and the error that names it.
fn input_limit(header: &[u8]) -> (usize, &'static str) {
    if header.starts_with(&[0x1f, 0x8b]) {
        (MAX_COMPRESSED_BYTES, "compressed project exceeds 64 MiB input limit")
    } else {
        (MAX_DOCUMENT_BYTES, "project exceeds 512 MiB input limit")
    }
}

/// Read caller-supplied input with the same gzip/plain caps as the slice API. Reads at most
/// the applicable limit plus one byte, even when metadata is unavailable or the input grows.
pub fn read_input(mut reader: impl Read) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    reader.by_ref().take(2).read_to_end(&mut bytes).map_err(|e| error(format!("project input: {e}")))?;
    let (limit, message) = input_limit(&bytes);
    reader.take((limit + 1 - bytes.len()) as u64).read_to_end(&mut bytes).map_err(|e| error(format!("project input: {e}")))?;
    if bytes.len() > limit {
        return Err(error(message));
    }
    Ok(bytes)
}

/// Decode bounded gzip/plain XML without any filesystem or network access.
pub fn read(bytes: &[u8], base_dir: Option<&str>, report: &mut Report) -> Result<Document> {
    let (limit, message) = input_limit(bytes);
    if bytes.len() > limit {
        return Err(error(message));
    }
    let expanded = if bytes.starts_with(&[0x1f, 0x8b]) {
        let mut expanded = Vec::new();
        flate2::read::MultiGzDecoder::new(bytes)
            .take(MAX_DOCUMENT_BYTES as u64 + 1)
            .read_to_end(&mut expanded)
            .map_err(|e| error(format!("gzip: {e}")))?;
        if expanded.len() > MAX_DOCUMENT_BYTES {
            return Err(error("expanded project exceeds 512 MiB limit"));
        }
        Cow::Owned(expanded)
    } else {
        Cow::Borrowed(bytes)
    };
    let xml = std::str::from_utf8(&expanded).map_err(|e| error(e.to_string()))?;
    let doc = roxmltree::Document::parse_with_options(xml, roxmltree::ParsingOptions { nodes_limit: MAX_NODES, ..Default::default() })
        .map_err(|e| error(e.to_string()))?;
    let root = doc.root_element();
    if root.tag_name().name() != "PremiereData" {
        return Err(error("expected PremiereData root"));
    }
    let objects = Objects::index(root, base_dir)?;
    // Scale with real document structure, not repeated references. Every visit still spends
    // subtree nodes and bytes, so a small document cannot request unbounded repeated decoding.
    let mut work_left = doc.descendants().len().saturating_mul(64).max(5_000_000);
    let links = link_groups(root, &mut work_left)?;
    let mut reader = Reader {
        objects: &objects,
        links,
        base_dir,
        work: &mut work_left,
        report,
        markers: markers::MasterMarkers::default(),
        item_count: 0,
        skipped_items: BTreeSet::new(),
        unsupported_effects: BTreeMap::new(),
        color_components: std::collections::HashSet::new(),
        decoded: DecodedText::default(),
    };
    let mut sequences = Vec::new();
    for n in root.children().filter(|n| n.has_tag_name("Sequence")) {
        sequences.push(reader.sequence(n)?);
    }
    let Reader { skipped_items, unsupported_effects, color_components, mut markers, .. } = reader;
    // A color component that no imported timeline clip reaches is not
    // imported; say so rather than drop it silently.
    // Every indexed color component once, whether it carries an ObjectID, an ObjectUID or both.
    let indexed: std::collections::HashSet<_> =
        objects.ids.values().chain(objects.uids.values()).filter(|n| is_color_component(**n)).map(|n| n.id()).collect();
    let unattached = indexed.difference(&color_components).count();
    if unattached > 0 {
        let components = if unattached == 1 { "component is" } else { "components are" };
        warning(report, format!("{unattached} Lumetri color {components} not on an imported timeline clip; not imported"));
    }
    // After the timeline: a master clip's media in the panel takes the markers no kept item took.
    let (bins, items) = items::read(root, &objects.ids, &objects.uids, base_dir, &mut work_left, report, &mut markers)?;
    // A project with bins or media but no sequence still imports them.
    if sequences.is_empty() && bins.is_empty() && items.is_empty() {
        return Err(Error::Empty);
    }
    validate_nesting(&sequences)?;
    // Validate the entire referenced graph before dropping unsupported clips, so skipping one
    // cannot hide malformed ticks, cycles or resource-limit violations elsewhere in its graph.
    for sequence in &mut sequences {
        for track in &mut sequence.tracks {
            track.items.retain(|item| !skipped_items.contains(&item.object_id));
        }
    }
    for ((effect, identifier), count) in unsupported_effects {
        let occurrences = if count == 1 { "occurrence" } else { "occurrences" };
        warning(report, format!("effect {effect} not rendered ({count} {occurrences}; identifier {identifier})"));
    }
    let relative_media =
        objects.relative_media.into_iter().filter_map(|(path, relative)| relative.filter(|r| *r != path).map(|r| (path, r))).collect();
    let saved_media = objects.saved_media.into_iter().filter_map(|(path, saved)| saved.filter(|s| *s != path).map(|s| (path, s))).collect();
    Ok(Document { sequences, relative_media, saved_media, bins, items })
}

/// The document's top-level objects by `ObjectID` and `ObjectUID`, and the sequence names and
/// media titles an unresolved source reference may fall back to.
struct Objects<'a, 'i> {
    ids: BTreeMap<&'a str, Node<'a, 'i>>,
    uids: BTreeMap<&'a str, Node<'a, 'i>>,
    /// Sequence names and ObjectUIDs; `None` for a name several sequences share.
    names: BTreeMap<Cow<'a, str>, Option<&'a str>>,
    /// Media titles and their paths, without the ambiguous titles.
    media: BTreeMap<String, String>,
    /// A stored media path's project-relative fallback; `None` when it was saved with several.
    relative_media: BTreeMap<String, Option<String>>,
    /// A resolved media path's saved spelling, when they differ; `None` when several lead to it.
    saved_media: BTreeMap<String, Option<String>>,
    /// Media titles naming different paths, or a path and media without one.
    ambiguous: BTreeSet<String>,
    /// Titles of media without a file path (generated, or saved without one).
    pathless: BTreeSet<String>,
}

impl<'a, 'i> Objects<'a, 'i> {
    /// Index the root's objects. Duplicate identifiers, sequences without a name or ObjectUID,
    /// overlong media titles or paths and too many sequences are errors.
    fn index(root: Node<'a, 'i>, base_dir: Option<&str>) -> Result<Self> {
        let mut objects = Objects {
            ids: BTreeMap::new(),
            uids: BTreeMap::new(),
            names: BTreeMap::new(),
            media: BTreeMap::new(),
            relative_media: BTreeMap::new(),
            saved_media: BTreeMap::new(),
            ambiguous: BTreeSet::new(),
            pathless: BTreeSet::new(),
        };
        let mut sequence_count = 0usize;
        for n in root.children().filter(Node::is_element) {
            for (attr, map) in [("ObjectID", &mut objects.ids), ("ObjectUID", &mut objects.uids)] {
                if let Some(id) = n.attribute(attr)
                    && map.insert(id, n).is_some()
                {
                    return Err(error(format!("duplicate {attr}: {id}")));
                }
            }
            if n.has_tag_name("Sequence") {
                sequence_count += 1;
                let name = child_text(n, "Name").ok_or_else(|| error("sequence without name"))?;
                let uid = n.attribute("ObjectUID").filter(|uid| !uid.is_empty()).ok_or_else(|| error("sequence without ObjectUID"))?;
                // Every item that uses the sequence copies this identifier into `nested_sequence`.
                if uid.len() > 4096 {
                    return Err(error("sequence identifier is too long"));
                }
                objects.names.entry(name).and_modify(|entry| *entry = None).or_insert(Some(uid));
            }
            if n.has_tag_name("Media") {
                objects.add_media(n, base_dir)?;
            }
        }
        if sequence_count > MAX_SEQUENCES {
            return Err(error("too many sequences"));
        }
        for title in &objects.ambiguous {
            objects.media.remove(title);
        }
        Ok(objects)
    }

    /// A `Media` object's title and path, and the project-relative fallback for its path.
    fn add_media(&mut self, n: Node<'a, 'i>, base_dir: Option<&str>) -> Result<()> {
        if child_text(n, "Title").is_some_and(|s| s.len() > 4096)
            || stored_media_path(n).is_some_and(|s| s.len() > 16384)
            || child_text(n, "RelativePath").is_some_and(|s| s.len() > 16384)
        {
            return Err(error("media title or path is too long"));
        }
        if let (Some(path), Some(relative)) = (media_path(n, base_dir), relative_media_path(n, base_dir)) {
            // One stored path saved with different relative paths has no single fallback, even when
            // one of them leads back to the path itself (that one is dropped afterwards).
            match self.relative_media.get(&path) {
                None => {
                    self.relative_media.insert(path, Some(relative));
                }
                Some(Some(known)) if *known != relative => {
                    self.relative_media.insert(path, None);
                }
                Some(_) => {}
            }
        }
        // Every spelling counts, the unchanged one too: `camera.mov` saved beside `/edit/camera.mov`
        // leaves no single original. Unchanged paths are dropped afterwards.
        if let (Some(path), Some(saved)) = (media_path(n, base_dir), stored_media_path(n)) {
            match self.saved_media.get(&path) {
                None => {
                    self.saved_media.insert(path, Some(saved.to_string()));
                }
                Some(Some(known)) if *known != saved => {
                    self.saved_media.insert(path, None);
                }
                Some(_) => {}
            }
        }
        // A title shared with media that has no path does not name one source either; only media
        // with a path can be a title's fallback.
        if let Some(title) = child_text(n, "Title") {
            match media_path(n, base_dir) {
                Some(path) => {
                    if self.pathless.contains(title.as_ref()) || self.media.get(title.as_ref()).is_some_and(|p| p != &path) {
                        self.ambiguous.insert(title.to_string());
                    }
                    self.media.insert(title.into_owned(), path);
                }
                None => {
                    if self.media.contains_key(title.as_ref()) {
                        self.ambiguous.insert(title.to_string());
                    }
                    self.pathless.insert(title.into_owned());
                }
            }
        }
        Ok(())
    }
}

/// The link group of every linked timeline item, by the item's ObjectID.
fn link_groups<'a>(root: Node<'a, '_>, work_left: &mut usize) -> Result<BTreeMap<&'a str, &'a str>> {
    let mut links = BTreeMap::new();
    for group in root.children().filter(|n| n.has_tag_name("Link")) {
        spend(work_left, group)?;
        let Some(id) = group.attribute("ObjectID") else { continue };
        // This shared identifier is copied into each linked item's `link`.
        if id.len() > 4096 {
            return Err(error("link group identifier is too long"));
        }
        for pointer in group.descendants().filter(|n| n.has_tag_name("TrackItem")) {
            let Some(item) = pointer.attribute("ObjectRef") else { continue };
            if links.insert(item, id).is_some_and(|old| old != id) {
                return Err(error("timeline item belongs to multiple link groups"));
            }
        }
    }
    Ok(links)
}

/// A sequence's frame size and rates, as its track groups state them.
#[derive(Default)]
struct SequenceFormat {
    frame_rect: Option<(u32, u32)>,
    frame_rate: Option<FrameRate>,
    sample_rate: Option<u32>,
}

impl SequenceFormat {
    /// A video track group's frame rate and `FrameRect`, or an audio track group's sample rate;
    /// every group of a kind must agree.
    fn add_group(&mut self, group: Node<'_, '_>, name: &str) -> Result<()> {
        if group.has_tag_name("VideoTrackGroup")
            && let Some(rate) = child(group, "TrackGroup").and_then(|group| child(group, "FrameRate"))
        {
            let rate = sequence_rate(&xml::text(rate))?;
            if self.frame_rate.is_some_and(|previous| previous != rate) {
                return Err(error(format!("{name}: conflicting video track group frame rates")));
            }
            self.frame_rate = Some(rate);
        }
        if group.has_tag_name("VideoTrackGroup")
            && let Some(rect) = child_text(group, "FrameRect")
        {
            let size = frame_rect_size(&rect)?;
            if self.frame_rect.is_some_and(|previous| previous != size) {
                return Err(error(format!("{name}: conflicting video track group frame sizes")));
            }
            self.frame_rect = Some(size);
        }
        if group.has_tag_name("AudioTrackGroup")
            && let Some(rate) = child(group, "TrackGroup").and_then(|g| child(g, "FrameRate"))
        {
            let raw = xml::text(rate).parse::<i64>().map_err(|_| error("invalid audio ticks per sample"))?;
            if raw <= 0 || TICKS_PER_SECOND % raw != 0 {
                return Err(error("invalid audio ticks per sample"));
            }
            let parsed = u32::try_from(TICKS_PER_SECOND / raw).map_err(|_| error("invalid audio sample rate"))?;
            if !(8000..=384000).contains(&parsed) || self.sample_rate.is_some_and(|old| old != parsed) {
                return Err(error("unsupported or conflicting audio sample rate"));
            }
            self.sample_rate = Some(parsed);
        }
        Ok(())
    }
}

/// What a timeline item's component chain holds.
#[derive(Default)]
struct Components {
    effects: Vec<String>,
    motion: BTreeMap<String, String>,
    motion_keys: BTreeMap<String, Param>,
    opacity: Option<f64>,
    blend_mode: Option<u32>,
    audio: BTreeMap<String, Param>,
    color: Vec<ColorComponent>,
    graphic: bool,
    text: Option<String>,
    /// The Lumetri components in the chain; they count as read only if the clip is kept.
    color_components: Vec<roxmltree::NodeId>,
}

/// Where a timeline item's picture or sound comes from, and its master clip's markers.
struct ItemSource {
    media_path: Option<String>,
    synthetic: Option<SyntheticMedia>,
    adjustment_layer: Option<String>,
    nested_sequence: Option<String>,
    media_markers: Vec<Marker>,
}

/// State shared while reading a document's sequences: the object index and link groups, the work
/// budget and report, and the item count, skipped clips and unsupported effects found so far.
struct Reader<'a, 'i, 'r> {
    objects: &'r Objects<'a, 'i>,
    links: BTreeMap<&'a str, &'a str>,
    base_dir: Option<&'r str>,
    work: &'r mut usize,
    report: &'r mut Report,
    /// Master clip markers, read once and taken by the first kept timeline item that uses each; the
    /// project panel's media takes the rest.
    markers: markers::MasterMarkers,
    item_count: usize,
    skipped_items: BTreeSet<String>,
    unsupported_effects: BTreeMap<(String, String), usize>,
    /// The Lumetri components kept timeline clips reached, so the rest can be reported.
    color_components: std::collections::HashSet<roxmltree::NodeId>,
    decoded: DecodedText<'a, 'i>,
}

/// Text payloads (caption blocks, static Source Text) decoded once per payload: any number of
/// timeline items can reference one, and each decode reads its whole payload.
#[derive(Default)]
struct DecodedText<'a, 'i> {
    decoded: std::collections::HashMap<roxmltree::NodeId, Option<String>>,
    /// The first element that holds each `BinaryHash`'s payload; indexed on first need.
    payloads: Option<std::collections::HashMap<&'a str, Node<'a, 'i>>>,
    /// Bytes of text handed out so far ([`MAX_RETAINED_TEXT`]).
    retained: usize,
}

impl<'a, 'i> DecodedText<'a, 'i> {
    /// [`caption_text`] of `element`'s payload, decoded on the payload's first use. Each copy
    /// handed out counts against [`MAX_RETAINED_TEXT`].
    fn get(&mut self, element: Node<'a, 'i>, work: &mut usize) -> Result<Option<String>> {
        let holder = self.holder(element, work)?;
        let text = self.decoded.entry(holder.id()).or_insert_with(|| caption_text(&xml::text(holder)));
        let len = text.as_ref().map_or(0, String::len);
        self.retained = self
            .retained
            .checked_add(len)
            .filter(|retained| *retained <= MAX_RETAINED_TEXT)
            .ok_or_else(|| error(format!("caption and Source Text exceed the {} MiB text limit", MAX_RETAINED_TEXT >> 20)))?;
        Ok(text.clone())
    }

    /// The element holding `element`'s payload. Premiere writes a payload once and leaves every
    /// other element with the same `BinaryHash` empty. Indexing the document is charged to the
    /// work budget once, one unit per node.
    fn holder(&mut self, element: Node<'a, 'i>, work: &mut usize) -> Result<Node<'a, 'i>> {
        let Some(hash) = element.attribute("BinaryHash").filter(|_| xml::text(element).is_empty()) else {
            return Ok(element);
        };
        let payloads = match &mut self.payloads {
            Some(payloads) => payloads,
            empty => {
                let root = element.document().root_element();
                *work = work.checked_sub(root.descendants().len()).ok_or_else(|| error("object graph traversal exceeds import work limit"))?;
                let mut index = std::collections::HashMap::new();
                for n in root.descendants().filter(|n| n.is_element() && !xml::text(*n).is_empty()) {
                    if let Some(hash) = n.attribute("BinaryHash") {
                        index.entry(hash).or_insert(n);
                    }
                }
                empty.insert(index)
            }
        };
        Ok(payloads.get(hash).copied().unwrap_or(element))
    }
}

impl<'a, 'i> Reader<'a, 'i, '_> {
    /// A sequence: its frame size and rates, its tracks and its markers.
    fn sequence(&mut self, n: Node<'a, 'i>) -> Result<Sequence> {
        spend(self.work, n)?;
        let name = child_text(n, "Name").map_or_else(|| "Sequence".to_string(), Cow::into_owned);
        let mut format = SequenceFormat::default();
        let mut tracks = Vec::new();
        let pointers = child(n, "TrackGroups")
            .into_iter()
            .flat_map(|groups| groups.children())
            .filter(|group| group.has_tag_name("TrackGroup"))
            .filter_map(|group| child(group, "Second"));
        for pointer in pointers {
            let Some(group) = referred(Some(pointer), &self.objects.ids, "ObjectRef") else {
                warning(self.report, format!("{name}: unresolved track group"));
                continue;
            };
            spend(self.work, group)?;
            let kind = if group.tag_name().name().starts_with("Video") {
                "video"
            } else if group.tag_name().name().starts_with("Audio") {
                "audio"
            } else {
                "caption"
            };
            format.add_group(group, &name)?;
            self.track_group(group, kind, &name, &mut tracks)?;
        }
        // The sequence frame is the video track group's `FrameRect`; the preview size is only the
        // fallback (it can differ: a 2560x1440 sequence previewing at 1920x1080), read only then.
        let (width, height) = match format.frame_rect {
            Some(size) => size,
            None => (
                dimension(value(n, "MZ.Sequence.PreviewFrameSizeWidth").as_deref(), 1920)?,
                dimension(value(n, "MZ.Sequence.PreviewFrameSizeHeight").as_deref(), 1080)?,
            ),
        };
        frame_size(width, height)?;
        let object_uid = n.attribute("ObjectUID").ok_or_else(|| error("sequence without ObjectUID"))?.to_string();
        let markers = markers::read(n, &self.objects.ids, self.work, self.report, &name)?;
        Ok(Sequence {
            object_uid,
            name,
            width,
            height,
            frame_rate: format.frame_rate,
            sample_rate: format.sample_rate,
            work_out: ticks(value(n, "MZ.WorkOutPoint").as_deref(), Tick::ZERO)?,
            markers,
            tracks,
        })
    }

    /// The tracks a track group lists, appended to the sequence's `tracks`.
    fn track_group(&mut self, group: Node<'a, 'i>, kind: &'static str, name: &str, tracks: &mut Vec<Track>) -> Result<()> {
        for (fallback, pointer) in group.descendants().filter(|n| n.has_tag_name("Track") && n.attribute("ObjectURef").is_some()).enumerate() {
            let Some(track) = referred(Some(pointer), &self.objects.uids, "ObjectURef") else {
                warning(self.report, format!("{name}: unresolved {kind} track"));
                continue;
            };
            spend(self.work, track)?;
            let track = self.track(track, kind, fallback, name, tracks)?;
            tracks.push(track);
        }
        Ok(())
    }

    /// A track and its timeline items. `fallback` is its index when it stores none; `tracks` are
    /// the sequence's tracks read before it.
    fn track(&mut self, track: Node<'a, 'i>, kind: &'static str, fallback: usize, name: &str, tracks: &[Track]) -> Result<Track> {
        // The track's own fields live in `ClipTrack/Track`; elements nested deeper (such as a
        // clip track item's `IsMuted`, which disables only that clip) are not the track's.
        let base = child(track, "ClipTrack").and_then(|c| child(c, "Track"));
        let index = base
            .and_then(|b| child_text(b, "Index"))
            .map(|s| s.parse::<usize>())
            .transpose()
            .map_err(|_| error("invalid track index"))?
            .unwrap_or(fallback);
        if index >= MAX_TRACKS || tracks.len() >= MAX_TRACKS * 3 {
            return Err(error("too many tracks"));
        }
        if tracks.iter().any(|t: &Track| t.kind == kind && t.index == index) {
            return Err(error("duplicate track index"));
        }
        let muted = base.and_then(|b| child_text(b, "IsMuted")).is_some_and(|s| s.eq_ignore_ascii_case("true") || s == "1")
            || (kind == "audio" && audio::fader_muted(track, &self.objects.ids, self.work, self.report, name)?);
        let locked = base.and_then(|b| child_text(b, "IsLocked")).is_some_and(|s| s.eq_ignore_ascii_case("true") || s == "1");
        let track_name = base
            .and_then(|b| child(b, "Node"))
            .and_then(|n| child(n, "Properties"))
            .and_then(|p| child_text(p, "MZ.TrackName"))
            .filter(|s| !s.trim().is_empty());
        if track_name.as_ref().is_some_and(|s| s.len() > 4096) {
            return Err(error("track name is too long"));
        }
        let track_name = track_name.map(Cow::into_owned);
        let mut items = Vec::new();
        for pointer in track.descendants().filter(|n| n.has_tag_name("TrackItem") && n.attribute("ObjectRef").is_some()) {
            let Some(item) = referred(Some(pointer), &self.objects.ids, "ObjectRef") else {
                warning(self.report, format!("{name}: unresolved timeline item"));
                continue;
            };
            if let Some(item) = self.item(item, kind)? {
                items.push(item);
            }
        }
        Ok(Track { kind: kind.into(), index, muted, name: track_name, locked, items })
    }

    /// A timeline item, or `None` for a transition item: transitions are read with the clips
    /// they join.
    fn item(&mut self, item: Node<'a, 'i>, kind: &'static str) -> Result<Option<Item>> {
        spend(self.work, item)?;
        self.item_count += 1;
        if self.item_count > 100_000 {
            return Err(error("too many timeline items"));
        }
        // TransitionItems are a separate list, not source clips (also separated
        // by upstream PR #1694). Their Head/Tail references are handled below.
        if item.tag_name().name().ends_with("TransitionTrackItem") {
            return Ok(None);
        }
        let start = ticks(value(item, "Start").as_deref(), Tick::ZERO)?;
        let end = ticks(value(item, "End").as_deref(), start)?;
        let sub = referred(descendant(item, "SubClip"), &self.objects.ids, "ObjectRef");
        if let Some(sub) = sub {
            spend(self.work, sub)?;
        }
        let label = sub.and_then(|s| child_text(s, "Name")).map_or_else(|| item.tag_name().name().to_string(), Cow::into_owned);
        let clip = referred(sub.and_then(|s| child(s, "Clip")), &self.objects.ids, "ObjectRef");
        if let Some(clip) = clip {
            spend(self.work, clip)?;
        }
        let mut source_in = signed_ticks(clip.and_then(|s| value(s, "InPoint")).as_deref(), Tick::ZERO)?;
        let mut source_out = match clip.and_then(|s| value(s, "OutPoint")) {
            Some(raw) => Some(signed_ticks(Some(&raw), Tick::ZERO)?),
            None => None,
        };
        if source_in < Tick::ZERO {
            // A slip past the source's first frame stores a negative in point. A project converted
            // from an older version can store the whole range before the source start (both points
            // negative); that range keeps its length. An out point before the in point stays an
            // inverted range, which skips the clip below.
            warning(self.report, format!("{label}: in point precedes the source start; clip starts at the source start"));
            if let Some(out) = source_out.filter(|out| *out < Tick::ZERO && *out >= source_in) {
                source_out = Some(Tick(out.0.checked_sub(source_in.0).ok_or_else(|| error("source time overflow"))?));
            }
            source_in = Tick::ZERO;
        }
        let source_out = match source_out {
            Some(out) => out,
            None => Tick(source_in.0.checked_add((end.0 - start.0).max(0)).ok_or_else(|| error("source time overflow"))?),
        };
        let speed =
            clip.and_then(|s| value(s, "PlaybackSpeed")).as_deref().unwrap_or("1").parse::<f64>().map_err(|_| error("invalid playback speed"))?;
        let unsupported = if end <= start {
            Some("timeline item must have positive duration")
        } else if !speed.is_finite()
            || !(0.001..=1000.0).contains(&speed)
            || source_out < source_in
            || source_out > Tick::MAX
            || !source_end_fits(source_in, end.0 - start.0, speed)
        {
            Some("unsupported playback speed or source range")
        } else {
            None
        };
        if let Some(reason) = unsupported {
            warning(self.report, format!("{label}: {reason}; clip skipped"));
            self.skipped_items.insert(item.attribute("ObjectID").unwrap_or("").to_string());
        }
        // A skipped clip's chain is still read and validated, but its grade is not imported.
        let mut parts = self.components(item, kind, &label)?;
        if unsupported.is_none() {
            self.color_components.extend(parts.color_components.iter().copied());
        }
        if kind == "caption" {
            parts.text = self.caption(item, &label)?;
        }
        let transitions = self.transitions(item, &label)?;
        let audio_category = value(item, "ESP.Tag").map(Cow::into_owned);
        let disabled =
            child(item, "ClipTrackItem").and_then(|c| child_text(c, "IsMuted")).is_some_and(|s| s.eq_ignore_ascii_case("true") || s == "1");
        let source = self.source(sub, clip, kind, &label, &mut parts, unsupported.is_some())?;
        Ok(Some(Item {
            object_id: item.attribute("ObjectID").unwrap_or("").into(),
            link: item.attribute("ObjectID").and_then(|id| self.links.get(id)).map(|id| (*id).to_string()),
            audio: parts.audio,
            color: parts.color,
            graphic: parts.graphic,
            disabled,
            motion_keys: parts.motion_keys,
            opacity: parts.opacity,
            blend_mode: parts.blend_mode,
            media_path: source.media_path,
            synthetic: source.synthetic,
            adjustment_layer: source.adjustment_layer,
            media_markers: source.media_markers,
            nested_sequence: source.nested_sequence,
            label,
            start,
            end,
            source_in,
            source_out,
            speed,
            text: parts.text,
            audio_category,
            effects: parts.effects,
            motion: parts.motion,
            transitions,
        }))
    }

    /// The item's component chain: effect names, Motion, Lumetri, intrinsic audio, and the text
    /// and shape layers that make it a graphic.
    fn components(&mut self, item: Node<'a, 'i>, kind: &str, label: &str) -> Result<Components> {
        let mut parts = Components::default();
        let chain = referred(descendant(item, "ComponentOwner").and_then(|n| child(n, "Components")), &self.objects.ids, "ObjectRef");
        if let Some(chain) = chain {
            spend(self.work, chain)?;
            for ptr in chain.descendants().filter(|n| n.has_tag_name("Component")) {
                let Some(c) = referred(Some(ptr), &self.objects.ids, "ObjectRef") else { continue };
                spend(self.work, c)?;
                self.component(c, kind, label, &mut parts)?;
            }
        }
        Ok(parts)
    }

    /// One component of an item's chain; a component the reader does not read into the
    /// document is counted for the report.
    fn component(&mut self, c: Node<'a, 'i>, kind: &str, label: &str, parts: &mut Components) -> Result<()> {
        let effect = value(c, "DisplayName").or_else(|| child_text(c, "FilterMatchName")).map_or_else(|| "Unknown".to_string(), Cow::into_owned);
        let match_name = child_text(c, "MatchName").or_else(|| child_text(c, "FilterMatchName"));
        let match_name = match_name.as_deref();
        if is_color_component(c) {
            // Reached by a clip: on video it imports; elsewhere the unsupported-effect count reports it.
            parts.color_components.push(c.id());
        }
        let is_text = matches!(match_name, Some("AE.ADBE Text" | "ADBE Text"));
        let is_shape = matches!(match_name, Some("AE.ADBE Shape" | "ADBE Shape"));
        parts.graphic |= is_text || is_shape;
        if is_shape {
            warning(self.report, format!("{label}: native shape retained as a graphic canvas; opaque path/appearance data is not rendered"));
        }
        if is_text {
            self.source_text(c, label, &mut parts.text)?;
        }
        if matches!(match_name, Some("AE.ADBE Motion" | "ADBE Motion")) {
            self.motion_params(c, parts)?;
        } else if kind == "video" && match_name == Some("AE.ADBE Opacity") {
            self.opacity_params(c, label, parts)?;
        } else if kind == "video" && is_color_component(c) {
            parts.color.push(color::read(c, &self.objects.ids, self.work, self.report)?);
        } else if kind == "audio" && match_name.is_some_and(|m| m.starts_with("Internal Volume") || m.starts_with("Internal Channel Volume")) {
            audio::read(c, match_name.unwrap_or_default(), &self.objects.ids, self.work, &mut parts.audio, self.report)?;
        } else if !is_text && !is_shape {
            let count = self.unsupported_effects.entry((effect.clone(), match_name.unwrap_or("unknown").to_string())).or_insert(0usize);
            *count = count.saturating_add(1);
        }
        parts.effects.push(effect);
        Ok(())
    }

    /// A text layer's static Source Text, added on a new line to `text`, which the item's text
    /// layers share. A layer whose text is empty adds nothing.
    fn source_text(&mut self, c: Node<'a, 'i>, label: &str, text: &mut Option<String>) -> Result<()> {
        let mut layer = None;
        // User-owned XML stores Source Text in parameter 1. InstanceName
        // is the renameable layer label, not the displayed text.
        for ptr in c.descendants().filter(|n| n.has_tag_name("Param")) {
            let Some(p) = referred(Some(ptr), &self.objects.ids, "ObjectRef") else { continue };
            spend(self.work, p)?;
            if child_text(p, "ParameterID").as_deref() == Some("1")
                && !child_text(p, "IsTimeVarying").is_some_and(|v| v.eq_ignore_ascii_case("true") || v == "1")
                && let Some(v) = child(p, "StartKeyframeValue").filter(|v| v.attribute("Encoding") == Some("base64"))
            {
                layer = self.decoded.get(v, self.work)?;
            }
        }
        match (layer, text.as_mut()) {
            (None, _) => warning(self.report, format!("{label}: static Source Text unavailable; layer name not used as visible text")),
            (Some(layer), _) if layer.is_empty() => {}
            (Some(layer), Some(text)) => {
                text.push('\n');
                text.push_str(&layer);
            }
            (Some(layer), None) => *text = Some(layer),
        }
        Ok(())
    }

    /// Motion's Position, Scale and Rotation: static values, or keyframes when animated.
    fn motion_params(&mut self, c: Node<'a, 'i>, parts: &mut Components) -> Result<()> {
        for ptr in c.descendants().filter(|n| n.has_tag_name("Param")) {
            if let Some(p) = referred(Some(ptr), &self.objects.ids, "ObjectRef") {
                spend(self.work, p)?;
                if let Some(key) = motion_parameter(p) {
                    if child_text(p, "IsTimeVarying").is_some_and(|v| v.eq_ignore_ascii_case("true") || v == "1") {
                        if parts.motion_keys.insert(key.to_string(), motion::read(p, key, self.report)?).is_some() {
                            return Err(error("duplicate animated Motion control"));
                        }
                    } else if let Some(v) = static_parameter_value(p) {
                        parts.motion.insert(key.to_string(), v.to_string());
                    }
                }
            }
        }
        Ok(())
    }

    /// Opacity's percent (`ParameterID` 1) and blend mode number (`ParameterID` 3), when static.
    /// The parameters' names are in the user's language and are not matched. An animated,
    /// unreadable or out-of-range value, and a blend mode number [`blend_mode_name`] does not
    /// know, are reported: no user-owned project seen animates either control.
    fn opacity_params(&mut self, c: Node<'a, 'i>, label: &str, parts: &mut Components) -> Result<()> {
        for ptr in c.descendants().filter(|n| n.has_tag_name("Param")) {
            let Some(p) = referred(Some(ptr), &self.objects.ids, "ObjectRef") else { continue };
            spend(self.work, p)?;
            let control = match child_text(p, "ParameterID").as_deref() {
                Some("1") => "Opacity",
                Some("3") => "blend mode",
                _ => continue,
            };
            // A parameter flagged time-varying that stores no keyframes has one value: static.
            let keyed = child_text(p, "Keyframes").is_some_and(|k| k.split(';').any(|entry| !entry.trim().is_empty()));
            if keyed && child_text(p, "IsTimeVarying").is_some_and(|v| v.eq_ignore_ascii_case("true") || v == "1") {
                warning(self.report, format!("{label}: animated {control} is not read"));
                continue;
            }
            let Some(value) = static_parameter_value(p).and_then(|v| v.parse::<f64>().ok()).filter(|v| v.is_finite()) else {
                warning(self.report, format!("{label}: {control} could not be read"));
                continue;
            };
            if control == "Opacity" {
                if (0.0..=100.0).contains(&value) {
                    parts.opacity = Some(value);
                } else {
                    warning(self.report, format!("{label}: Opacity {value} is outside 0 to 100; not read"));
                }
            } else if value.fract() == 0.0 && (0.0..=f64::from(u32::MAX)).contains(&value) {
                let number = value as u32;
                if blend_mode_name(number).is_none() {
                    warning(self.report, format!("{label}: blend mode number {number} is not known; the clip is left at normal blending"));
                }
                parts.blend_mode = Some(number);
            } else {
                warning(self.report, format!("{label}: {control} could not be read"));
            }
        }
        Ok(())
    }

    /// A caption item's text, from its `BlockVectorItem`.
    fn caption(&mut self, item: Node<'a, 'i>, label: &str) -> Result<Option<String>> {
        let block = referred(descendant(item, "BlockVectorItem"), &self.objects.ids, "ObjectRef");
        if let Some(block) = block {
            spend(self.work, block)?;
        }
        let data = block.and_then(|b| child(b, "FormattedTextData"));
        let text = match data {
            Some(data) => self.decoded.get(data, self.work)?,
            None => None,
        };
        if text.is_none() {
            warning(self.report, format!("{label}: caption text could not be decoded"));
        }
        Ok(text)
    }

    /// The item's head and tail transitions; one that ends before it starts is skipped.
    fn transitions(&mut self, item: Node<'a, 'i>, label: &str) -> Result<Vec<SourceTransition>> {
        let mut transitions = Vec::new();
        for key in ["HeadTransition", "TailTransition"] {
            if let Some(t) = referred(descendant(item, key), &self.objects.ids, "ObjectRef") {
                spend(self.work, t)?;
                let name = value(t, "DisplayName").map_or_else(|| "Transition".to_string(), Cow::into_owned);
                let start = signed_ticks(value(t, "Start").as_deref(), Tick::ZERO)?;
                let end = signed_ticks(value(t, "End").as_deref(), start)?;
                if end < start {
                    warning(self.report, format!("{label}: {name} end precedes start; transition skipped"));
                    continue;
                }
                transitions.push(SourceTransition {
                    object_id: t.attribute("ObjectID").unwrap_or("").to_string(),
                    start: t.tag_name().name().ends_with("TransitionTrackItem").then_some(start),
                    end: t.tag_name().name().ends_with("TransitionTrackItem").then_some(end),
                    head: key == "HeadTransition",
                    name,
                    duration: end - start,
                });
            }
        }
        Ok(transitions)
    }

    /// The item's source: media, generated media, a nested sequence or an adjustment layer, by
    /// title for an unresolved reference. Generated graphic media sets `parts.graphic`. A `skipped`
    /// item does not take its master clip's markers.
    fn source(
        &mut self,
        sub: Option<Node<'a, 'i>>,
        clip: Option<Node<'a, 'i>>,
        kind: &str,
        label: &str,
        parts: &mut Components,
        skipped: bool,
    ) -> Result<ItemSource> {
        let target = source_target(clip, &self.objects.ids, &self.objects.uids, self.work)?;
        let generated = target.filter(|n| n.has_tag_name("Media")).and_then(|n| Some((n, synthetic_code(n)?)));
        let master = referred(sub.and_then(|s| child(s, "MasterClip")), &self.objects.uids, "ObjectURef");
        // An adjustment layer's master clip is flagged over generated black video.
        let adjustment_layer = master
            .filter(|_| kind == "video")
            .filter(|m| child_text(*m, "IsAdjustmentLayer").is_some_and(|v| v.eq_ignore_ascii_case("true") || v == "1"))
            .and_then(|m| m.attribute("ObjectUID"))
            .map(str::to_string);
        let mut synthetic = None;
        match &generated {
            _ if adjustment_layer.is_some() => {}
            // A graphic's canvas; its text and shapes are read from the components.
            Some((_, code)) if code == "GRFV" => parts.graphic = true,
            // The source of caption clips; their text is read with the caption track.
            Some((_, code)) if code == "SCPF" => {}
            Some((media, code)) => {
                let media = media.attribute("ObjectUID").or_else(|| media.attribute("ObjectID")).unwrap_or("").to_string();
                synthetic = Some(SyntheticMedia { code: code.clone(), media });
            }
            None => {}
        }
        let mut media_path = target.filter(|n| n.has_tag_name("Media")).and_then(|n| media_path(n, self.base_dir));
        let mut nested_sequence = target.filter(|n| n.has_tag_name("Sequence")).and_then(|n| n.attribute("ObjectUID")).map(str::to_string);
        if adjustment_layer.is_some() {
            media_path = None;
            nested_sequence = None;
        }
        if parts.graphic {
            // Generated graphic media may have an internal numeric pseudo-path.
            // It is a native canvas, not a missing filesystem asset.
            media_path = None;
            nested_sequence = None;
        }
        if media_path.is_none()
            && nested_sequence.is_none()
            && generated.is_none()
            && adjustment_layer.is_none()
            && kind != "caption"
            && !parts.graphic
            && parts.text.is_none()
        {
            if target.is_some_and(|n| n.has_tag_name("Media")) {
                // The reference names this media: another media item with its title is a
                // different file, so the title fallback is only for unresolved references.
                warning(self.report, format!("{label}: source media has no file path; left offline"));
            } else {
                (media_path, nested_sequence) = self.title_fallback(label);
            }
        }
        if let Some(path) = &media_path {
            *self.work = self.work.checked_sub(path.len() / 64).ok_or_else(|| error("media reference work limit exceeded"))?;
        }
        if let Some(uid) = &nested_sequence {
            *self.work = self.work.checked_sub(uid.len() / 64).ok_or_else(|| error("sequence reference work limit exceeded"))?;
        }
        let media_markers = if media_path.is_some() { self.media_markers(master, label, skipped)? } else { Vec::new() };
        Ok(ItemSource { media_path, synthetic, adjustment_layer, nested_sequence, media_markers })
    }

    /// The media path or nested sequence an unresolved source reference names by its title. A
    /// title several sources share, or both media and a sequence use, is refused.
    fn title_fallback(&mut self, label: &str) -> (Option<String>, Option<String>) {
        let objects = self.objects;
        let named_sequence = objects.names.get(label).copied().flatten();
        let named_media = objects.media.get(label);
        if objects.ambiguous.contains(label) || objects.names.get(label) == Some(&None) || (named_sequence.is_some() && named_media.is_some()) {
            warning(self.report, format!("{label}: unresolved source reference; ambiguous title fallback refused; left offline"));
            (None, None)
        } else if named_sequence.is_some() || named_media.is_some() {
            warning(self.report, format!("{label}: unresolved source reference; using title fallback"));
            (named_media.cloned(), named_sequence.map(str::to_string))
        } else {
            (None, None)
        }
    }

    /// The markers of the item's master clip, if no earlier item took them. Read once per master
    /// clip, onto the first kept timeline item that uses it: re-reading for every cut would repeat
    /// the work, the warnings and the copy. A `skipped` item only reads them: the reader drops it,
    /// and they would be lost with it.
    fn media_markers(&mut self, master: Option<Node<'a, 'i>>, label: &str, skipped: bool) -> Result<Vec<Marker>> {
        let Some(master) = master else { return Ok(Vec::new()) };
        if skipped {
            self.markers.read(master, &self.objects.ids, self.work, self.report, label)?;
            return Ok(Vec::new());
        }
        self.markers.take(master, &self.objects.ids, self.work, self.report, label)
    }
}

/// Refuse cyclic nesting, and nesting more than 64 sequences deep.
fn validate_nesting(sequences: &[Sequence]) -> Result<()> {
    /// How many sequences deep the nesting below `name` goes, memoised in `depths`; `active` is the
    /// path being walked.
    fn depth(name: &str, graph: &BTreeMap<&str, &Sequence>, active: &mut BTreeSet<String>, depths: &mut BTreeMap<String, usize>) -> Result<usize> {
        if let Some(&n) = depths.get(name) {
            return Ok(n);
        }
        if active.len() >= 64 || !active.insert(name.to_string()) {
            return Err(error("cyclic or too-deep nested sequences"));
        }
        let mut longest = 1;
        if let Some(seq) = graph.get(name) {
            for child in seq.tracks.iter().flat_map(|t| &t.items).filter_map(|i| i.nested_sequence.as_deref()) {
                longest = longest.max(1 + depth(child, graph, active, depths)?);
            }
        }
        if longest > 64 {
            return Err(error("nested sequences exceed 64 levels"));
        }
        active.remove(name);
        depths.insert(name.to_string(), longest);
        Ok(longest)
    }
    let graph: BTreeMap<_, _> = sequences.iter().map(|s| (s.object_uid.as_str(), s)).collect();
    let mut depths = BTreeMap::new();
    for seq in sequences {
        depth(&seq.object_uid, &graph, &mut BTreeSet::new(), &mut depths)?;
    }
    Ok(())
}

/// [`read`] without a project folder, and its report.
#[cfg(test)]
fn read_test(bytes: &[u8]) -> Result<(Document, Report)> {
    let mut report = Report::default();
    let document = read(bytes, None, &mut report)?;
    Ok((document, report))
}

#[cfg(test)]
mod fidelity_tests;
#[cfg(test)]
mod hardening_tests;
#[cfg(test)]
mod limits_tests;
#[cfg(test)]
mod picture_tests;
#[cfg(test)]
mod reference_tests;
#[cfg(test)]
mod unit_tests;

/// Whether a clip's source end stays within [`Tick::MAX`], computed as the importer computes it:
/// craft-timeline's `TrackItem::source_out` adds the scaled duration, rounded to a tick, to
/// `source_in`. A floating-point sum loses single ticks near the limit, so it is not used.
fn source_end_fits(source_in: Tick, duration: i64, speed: f64) -> bool {
    let scaled = (duration as f64 * speed.abs()).round();
    // `as` saturates, so the bound is checked before the conversion
    scaled <= Tick::MAX.0 as f64 && source_in.0.checked_add(scaled as i64).is_some_and(|end| end <= Tick::MAX.0)
}
