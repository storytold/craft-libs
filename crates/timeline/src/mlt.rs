//! MLT XML: Kdenlive projects (`.kdenlive`) and plain MLT documents (`.mlt`). Import only.
//!
//! Written from the public MLT documentation (mltframework.org: *MLT XML*, *Framework Design*,
//! *Profiles*) and from looking at project files Kdenlive writes; MLT and Kdenlive source (both
//! copyleft) were not consulted.
//!
//! What is read:
//!
//! - `<profile>`: frame size, frame rate and pixel aspect become the sequence settings. Without
//!   one, MLT's default (DV PAL: 720×576 at 25 fps), with an info entry.
//! - Producers and chains with a `resource`: file media, one item per file (relative paths
//!   resolve against `<mlt root>`, else the document's directory). While Kdenlive plays a proxy,
//!   `resource` is the proxy: the file is `kdenlive:originalurl`. `color` producers become
//!   colour mattes (Black Video for black). The clips of the bin (the playlist `<mlt producer>`
//!   names, Kdenlive's `main_bin`) are imported even when the timeline doesn't use them.
//! - The timeline: the tractor `<mlt producer>` names, else the last tractor of the document. In
//!   documents without Kdenlive properties a playlist can be it too (MLT plays the last producer). A tractor whose only track is another multitrack tractor is
//!   a wrapper (a project tractor around a Kdenlive sequence) and is looked through.
//!   Each track is a playlist, or a tractor of playlists (a Kdenlive track: its playlists share
//!   the track). In a playlist, `<entry producer in out>` is a clip (`out` is inclusive: a
//!   producer runs from `in` to `length - 1`) and `<blank length>` a gap. An entry without
//!   `in` / `out` takes its producer's. On a producer written in an entry or in place of one they
//!   are that entry's alone.
//! - Track kind: audio when flagged `kdenlive:audio_track`; in documents without Kdenlive
//!   properties, when the track hides its video but not its audio (`hide="video"`). A video track
//!   whose picture is hidden, or an audio track whose sound is, is not enabled; where only one of a
//!   track's playlists hides it, that playlist's clips are not. Video tracks keep
//!   MLT's stacking order (the first is V1, at the bottom). Kdenlive stacks its audio tracks under
//!   the video ones, A1 nearest them, so the last audio track of a Kdenlive document is A1; other
//!   documents keep their order. The black background under the tracks is left out.
//!   `kdenlive:track_name` and `kdenlive:locked_track` are kept. A video track that doesn't hide its
//!   sound (Kdenlive's always do) plays it too: its clips' sound gets an audio track.
//! - Times: frame counts, clock values (`HH:MM:SS.mmm`, also `MM:SS.mmm`, with `.` or `,`
//!   before the fraction, rounded to the nearest frame) and SMPTE timecode (`HH:MM:SS:FF`,
//!   drop-frame `HH:MM:SS;FF`), all at the profile's rate.
//! - A video clip and an audio clip that play the same media over the same time are linked,
//!   as Kdenlive groups the two halves of a clip.
//!
//! Not imported, each named in the [`Report`] (a clip is left as a gap): transitions, filters
//! and links (effects), title clips, speed changes (`timewarp`), nested timelines and documents, the
//! other sequences, guides, clip markers and bin folders with clips in them. Kdenlive's own track plumbing (filters and
//! transitions marked `internal_added`, and its `audiolevel` meters) is not an edit and is left out
//! without a report entry.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::rc::Rc;

use craft_time::fields_to_frames;

use crate::build::{Builder, Imported, MAX_IMPORTED_TRACKS, MediaSpec, empty_sequence, kind_from_ext, media_info, settings_for};
use crate::interchange::{Generator, ItemId, MediaKind, Sequence, SequenceSettings, TrackItem, TrackKind};
use crate::path::{file_name, resolve_path};
use crate::rates::FrameRate;
use crate::report::Report;
use crate::time::Tick;
use crate::xml::{Node, children, elements};
use crate::{Error, Format, ImportOptions, Result};

/// Deepest chain of wrapper tractors looked through.
const MAX_DEPTH: usize = 16;
/// Positions beyond 30 days are refused as damaged.
const MAX_SECONDS: i128 = 30 * 86_400;
/// Elements that may always be read for the timeline's tracks. Tracks name their playlists, so a
/// small document can play one long playlist on every track; a document with more elements than
/// this may read as many as it has, twice over.
const MIN_TRACK_ELEMENTS: usize = 100_000;
/// Longest clip name kept, in characters: every clip of a producer has a copy.
const MAX_NAME: usize = 255;
/// Longest `<mlt root>` used, in bytes (Linux's longest path): every media path has a copy.
const MAX_ROOT: usize = 4096;

/// What a `<property>` holds: its `value` attribute, else its text.
fn value<'a>(property: Node<'a>) -> &'a str {
    property.attribute("value").or_else(|| property.text()).unwrap_or("")
}

/// A property: a `<property name>` child, else an attribute of that name.
fn prop<'a>(n: Node<'a>, name: &str) -> Option<&'a str> {
    match children(n, "property").find(|p| p.attribute("name") == Some(name)) {
        Some(p) => Some(value(p)),
        None => n.attribute(name),
    }
}

/// A property's trimmed value, if it has one.
fn filled<'a>(n: Node<'a>, name: &str) -> Option<&'a str> {
    prop(n, name).map(str::trim).filter(|v| !v.is_empty())
}

fn is_producer_like(n: Node<'_>) -> bool {
    matches!(n.name(), "producer" | "chain" | "playlist" | "tractor")
}

/// A playlist that isn't the bin, which Kdenlive and Shotcut name on the root: it is not what the
/// document plays.
fn is_plain_playlist(n: Node<'_>) -> bool {
    n.name() == "playlist" && !matches!(n.attribute("id"), Some("main_bin" | "main bin"))
}

/// A non-negative decimal integer (at most 18 digits).
fn digits(s: &str) -> Option<i128> {
    if s.is_empty() || s.len() > 18 || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    s.parse().ok()
}

/// A time value as a frame count at `rate`: frames (`125`), a clock value (`HH:MM:SS.mmm` or
/// `MM:SS.mmm`, `.` or `,` before the fraction, rounded to the nearest frame) or SMPTE timecode
/// (`HH:MM:SS:FF`, drop-frame `HH:MM:SS;FF`). `None` for anything else, negative values included.
fn parse_time(s: &str, rate: FrameRate) -> Option<i64> {
    let s = s.trim();
    let field = |p: &str| digits(p).and_then(|v| i64::try_from(v).ok());
    if !s.contains([':', ';']) {
        return field(s);
    }
    let parts: Vec<&str> = s.splitn(5, [':', ';']).collect();
    match parts.as_slice() {
        [h, m, sec, f] if !s.contains(['.', ',']) => {
            let frames = fields_to_frames(field(h)?, field(m)?, field(sec)?, field(f)?, rate.sane(), s.contains(';'));
            (frames >= 0).then_some(frames)
        }
        [_, _] | [_, _, _] if !s.contains(';') => clock_frames(&parts, rate),
        _ => None,
    }
}

/// `HH:MM:SS.fff` (or `MM:SS.fff`) to the nearest frame.
fn clock_frames(parts: &[&str], rate: FrameRate) -> Option<i64> {
    let (last, whole) = parts.split_last()?;
    let mut secs: i128 = 0;
    for p in whole {
        secs = secs.checked_mul(60)?.checked_add(digits(p)?)?;
    }
    let (int, frac) = last.split_once(['.', ',']).unwrap_or((last, ""));
    secs = secs.checked_mul(60)?.checked_add(digits(int)?)?;
    if !frac.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    // Eighteen digits are the most that fit the sums below, and far finer than any frame.
    let frac = frac.get(..frac.len().min(18)).unwrap_or("");
    let scale = 10i128.checked_pow(u32::try_from(frac.len()).ok()?)?;
    let frac = if frac.is_empty() { 0 } else { digits(frac)? };
    let r = rate.sane();
    let (num, den) = (i128::from(r.num), i128::from(r.den));
    // The whole seconds' frames, then the rest of a frame they leave with the fraction's.
    let whole = secs.checked_mul(num)?;
    let rest = (whole % den).checked_mul(scale)?.checked_add(frac.checked_mul(num)?)?;
    let unit = den.checked_mul(scale)?;
    i64::try_from((whole / den).checked_add(rest.checked_add(unit / 2)? / unit)?).ok()
}

/// Pairs of hex digits as bytes.
fn hex_bytes(h: &str) -> Option<Vec<u8>> {
    if !h.len().is_multiple_of(2) || !h.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    (0..h.len()).step_by(2).map(|i| h.get(i..i + 2).and_then(|b| u8::from_str_radix(b, 16).ok())).collect()
}

/// A `color` producer's colour as RGBA bytes: `0xRRGGBBAA`, `0xRRGGBB`, `#AARRGGBB`, `#RRGGBB`,
/// `black`, `white` or `transparent`.
fn parse_rgba(s: &str) -> Option<[u8; 4]> {
    let s = s.trim();
    if let Some(h) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        return match hex_bytes(h)?.as_slice() {
            [r, g, b, a] => Some([*r, *g, *b, *a]),
            [r, g, b] => Some([*r, *g, *b, 255]),
            _ => None,
        };
    }
    if let Some(h) = s.strip_prefix('#') {
        return match hex_bytes(h)?.as_slice() {
            [a, r, g, b] => Some([*r, *g, *b, *a]),
            [r, g, b] => Some([*r, *g, *b, 255]),
            _ => None,
        };
    }
    match s.to_ascii_lowercase().as_str() {
        "black" => Some(OPAQUE_BLACK),
        "white" => Some([255, 255, 255, 255]),
        "transparent" => Some([0, 0, 0, 0]),
        _ => None,
    }
}

const OPAQUE_BLACK: [u8; 4] = [0, 0, 0, 255];

fn is_color(p: Node<'_>) -> bool {
    matches!(filled(p, "mlt_service"), Some("color" | "colour"))
}

fn is_black(p: Node<'_>) -> bool {
    is_color(p) && prop(p, "resource").and_then(parse_rgba) == Some(OPAQUE_BLACK)
}

/// The media file a producer plays: the original while Kdenlive plays a proxy (`-` is none).
fn media_file<'a>(p: Node<'a>) -> Option<&'a str> {
    let original = filled(p, "kdenlive:proxy").filter(|proxy| *proxy != "-").and_then(|_| filled(p, "kdenlive:originalurl"));
    original.or_else(|| filled(p, "resource"))
}

/// The name a producer's clips get: Kdenlive's clip name, else the file name, else the id.
fn clip_name(p: Node<'_>) -> String {
    let name = match filled(p, "kdenlive:clipname") {
        Some(n) => n,
        None if is_color(p) => "Color",
        None => media_file(p).map(file_name).or_else(|| p.attribute("id")).unwrap_or("Clip"),
    };
    name.chars().take(MAX_NAME).collect()
}

/// What a tractor's `<track hide>` turns off.
#[derive(Clone, Copy, Default)]
struct Hidden {
    picture: bool,
    sound: bool,
}

impl Hidden {
    fn of(track: Node<'_>) -> Self {
        let hide = track.attribute("hide").unwrap_or("");
        Self { picture: matches!(hide, "video" | "both"), sound: matches!(hide, "audio" | "both") }
    }

    fn or(self, other: Self) -> Self {
        Self { picture: self.picture || other.picture, sound: self.sound || other.sound }
    }

    fn hides(self, kind: TrackKind) -> bool {
        match kind {
            TrackKind::Video => self.picture,
            TrackKind::Audio => self.sound,
        }
    }
}

/// An element a tractor plays as a track.
#[derive(Clone, Copy)]
struct TrackRef<'a> {
    node: Node<'a>,
    hidden: Hidden,
}

/// The element a document plays as its timeline, and its tracks.
struct Timeline<'a> {
    node: Node<'a>,
    /// The element the document names or ends with: `node`, or a wrapper around it.
    outer: Node<'a>,
    tracks: Vec<TrackRef<'a>>,
}

/// A timeline track as read, before it gets its place among the sequence's tracks.
struct ReadTrack {
    kind: TrackKind,
    name: Option<String>,
    enabled: bool,
    locked: bool,
    /// Clips by start, none overlapping another of its layer. The first layer is the track; clips
    /// that overlap one there (Kdenlive's same-track mixes) are in the next, a track of its own.
    layers: Vec<BTreeMap<Tick, TrackItem>>,
}

impl ReadTrack {
    /// Put a clip on the first layer with room for it; the clip back if there can be no more layers.
    fn place(&mut self, clip: TrackItem) -> Option<TrackItem> {
        let free = |l: &BTreeMap<Tick, TrackItem>| l.range(..clip.end()).next_back().is_none_or(|(_, o)| o.end() <= clip.start);
        if let Some(layer) = self.layers.iter_mut().find(|l| free(l)) {
            layer.insert(clip.start, clip);
        } else if self.layers.len() < MAX_IMPORTED_TRACKS {
            self.layers.push(BTreeMap::from([(clip.start, clip)]));
        } else {
            return Some(clip);
        }
        None
    }
}

/// What a producer brings to the timeline.
#[derive(Clone, Copy)]
enum Source {
    Media(Media),
    /// Not imported; what it is, for the report.
    Skipped(&'static str),
}

/// A media item, and what of it a producer plays.
#[derive(Clone, Copy)]
struct Media {
    item: ItemId,
    picture: bool,
    sound: bool,
}

impl Media {
    fn plays(self, kind: TrackKind) -> bool {
        match kind {
            TrackKind::Video => self.picture || !self.sound,
            TrackKind::Audio => self.sound,
        }
    }
}

/// What every entry of a producer needs of it.
struct Producer {
    name: String,
    first: Option<i64>,
    last: Option<i64>,
}

/// An entry of a playlist that plays media.
struct Entry {
    media: Media,
    name: String,
    start: Tick,
    duration: Tick,
    source_in: Tick,
}

struct Imp<'a, 'c, 'r> {
    b: Builder<'c>,
    report: &'r mut Report,
    report_limit: Option<usize>,
    rate: FrameRate,
    size: (u32, u32),
    /// Last frame a position may reach ([`MAX_SECONDS`] at the profile's rate).
    max_frames: i64,
    base_dir: Option<String>,
    /// The document carries Kdenlive properties (its tracks say whether they are audio).
    kdenlive: bool,
    by_id: HashMap<&'a str, Node<'a>>,
    /// Producers written inside an entry or a playlist: their edit points are that entry's, not theirs.
    in_place: HashSet<usize>,
    producers: HashMap<usize, Rc<Producer>>,
    sources: HashMap<usize, Source>,
    /// How many more elements the tracks may read; `None` once a track did not fit.
    elements_left: Option<usize>,
}

/// Read a Kdenlive project or an MLT document. Media paths are resolved against the document's
/// `root`, else `opts.base_dir`. What cannot be represented is in `report`.
pub fn import(text: &str, opts: &ImportOptions, report: &mut Report) -> Result<Imported> {
    import_with_report_limit(text, opts, report, None)
}
/// Read MLT XML with an optional distinct-diagnostic limit.
pub fn import_with_report_limit(text: &str, opts: &ImportOptions, report: &mut Report, report_limit: Option<usize>) -> Result<Imported> {
    let doc = crate::xml::parse(text).map_err(|e| Error::parse(Format::Mlt, e))?;
    let root = Node(&doc);
    if root.name() != "mlt" {
        return Err(Error::parse(Format::Mlt, format!("the root element is <{}>, not <mlt>", root.name())));
    }
    let mut by_id = HashMap::new();
    for n in root.descendants().filter(|n| is_producer_like(*n)) {
        if let Some(id) = n.attribute("id") {
            by_id.entry(id).or_insert(n);
        }
    }
    let in_place = root
        .descendants()
        .filter(|n| matches!(n.name(), "entry" | "playlist"))
        .flat_map(|n| elements(n).filter(|p| is_producer_like(*p)).map(|p| p.id()))
        .collect();
    let kdenlive = root.descendants().any(|n| n.name() == "property" && n.attribute("name").is_some_and(|p| p.starts_with("kdenlive:")));
    let (rate, size, par) = profile(root, report, report_limit);
    let r = rate.sane();
    let max_frames = i64::try_from(MAX_SECONDS * i128::from(r.num) / i128::from(r.den)).unwrap_or(i64::MAX);
    let base_dir = match root.attribute("root").map(str::trim).filter(|d| !d.is_empty()) {
        Some(d) if d.len() > MAX_ROOT => {
            report.warn_limited(report_limit, "the document's root folder is too long to be a path and was ignored");
            opts.base_dir.map(str::to_string)
        }
        Some(d) => Some(resolve_path(d, opts.base_dir)),
        None => opts.base_dir.map(str::to_string),
    };
    let name = opts.name.filter(|n| !n.trim().is_empty());
    let mut imp = Imp {
        b: Builder::new(name.unwrap_or("Kdenlive Project"), opts.catalog),
        report,
        report_limit,
        rate,
        size,
        max_frames,
        base_dir,
        kdenlive,
        by_id,
        in_place,
        producers: HashMap::new(),
        sources: HashMap::new(),
        elements_left: Some(root.descendants().count().saturating_mul(2).max(MIN_TRACK_ELEMENTS)),
    };
    imp.undefined_tracks(root);
    let timeline = imp.timeline(root).ok_or(Error::Empty)?;
    imp.bin(root, &timeline);
    let settings = SequenceSettings { par, ..settings_for(rate, size.0, size.1, false) };
    let seq_name = filled(timeline.node, "kdenlive:clipname").or(name).unwrap_or("Timeline");
    imp.sequence(seq_name, settings, &timeline.tracks);
    imp.other_timelines(root, timeline.outer);
    imp.report_skipped(root);
    let mut imported = imp.b.finish();
    imported.bound_with_report_limit(report, report_limit);
    Ok(imported)
}

/// Sequence frame rate, frame size and pixel aspect from `<profile>`.
fn profile(root: Node<'_>, report: &mut Report, limit: Option<usize>) -> (FrameRate, (u32, u32), (u32, u32)) {
    let Some(p) = root.descendants().find(|n| n.name() == "profile") else {
        report.info_limited(limit, "the document has no <profile>: read with MLT's default, DV PAL (720×576 at 25 fps)");
        return (FrameRate::FPS_25, (720, 576), (59, 54));
    };
    let int = |name: &str| prop(p, name).and_then(|v| v.trim().parse::<i64>().ok());
    let rate = match (int("frame_rate_num"), int("frame_rate_den")) {
        // 1 to 1000 frames per second
        (Some(n), Some(d)) if d > 0 && n >= d && n <= d.saturating_mul(1000) => FrameRate::new(n, d),
        _ => {
            report.warn_limited(limit, "the profile's frame rate is missing or out of range: read as 25 fps");
            FrameRate::FPS_25
        }
    };
    let within = |name: &str, range: std::ops::RangeInclusive<i64>| int(name).filter(|v| range.contains(v)).and_then(|v| u32::try_from(v).ok());
    let size = match (within("width", 16..=16_384), within("height", 16..=16_384)) {
        (Some(w), Some(h)) => (w, h),
        _ => {
            report.warn_limited(limit, "the profile's frame size is missing or out of range: read as 1920×1080");
            (1920, 1080)
        }
    };
    let par = within("sample_aspect_num", 1..=1000).zip(within("sample_aspect_den", 1..=1000)).unwrap_or((1, 1));
    (rate, size, par)
}

impl<'a> Imp<'a, '_, '_> {
    fn warn(&mut self, message: impl Into<String>) {
        self.report.warn_limited(self.report_limit, message);
    }

    fn time(&self, n: Node<'_>, name: &str) -> Option<i64> {
        prop(n, name).and_then(|v| parse_time(v, self.rate))
    }

    /// Whether an element has a time there that can't be read.
    fn unreadable(&self, n: Node<'_>, name: &str) -> bool {
        prop(n, name).is_some() && self.time(n, name).is_none()
    }

    /// The producer, playlist or tractor an element's `producer` attribute names.
    fn named(&self, n: Node<'a>) -> Option<Node<'a>> {
        n.attribute("producer").and_then(|id| self.by_id.get(id)).copied()
    }

    /// Take an element and those in it from what may still be read for the tracks. False once that
    /// is used up, with a report entry the first time.
    fn spend(&mut self, n: Node<'a>) -> bool {
        let Some(left) = self.elements_left else { return false };
        self.elements_left = left.checked_sub(n.descendants().take(left.saturating_add(1)).count());
        if self.elements_left.is_none() {
            self.warn("the timeline's tracks play the same playlists too many times: the rest were skipped");
        }
        self.elements_left.is_some()
    }

    /// The tracks a tractor plays, in MLT order (the first is the bottom of the stack). Tracks
    /// naming an undefined producer are left out ([`Imp::undefined_tracks`] reports them).
    fn tracks_of(&self, t: Node<'a>) -> Vec<TrackRef<'a>> {
        let mut out = Vec::new();
        for c in elements(t) {
            match c.name() {
                "track" => out.extend(self.track_ref(c)),
                "multitrack" => {
                    for m in elements(c) {
                        if m.name() == "track" {
                            out.extend(self.track_ref(m));
                        } else if is_producer_like(m) {
                            out.push(TrackRef { node: m, hidden: Hidden::default() });
                        }
                    }
                }
                _ => {}
            }
        }
        out
    }

    fn track_ref(&self, track: Node<'a>) -> Option<TrackRef<'a>> {
        let node = match track.attribute("producer") {
            Some(_) => self.named(track),
            None => elements(track).find(|n| is_producer_like(*n)),
        }?;
        Some(TrackRef { node, hidden: Hidden::of(track) })
    }

    /// The playlists of a tractor that plays nothing else: one timeline track (Kdenlive's tracks).
    fn track_playlists(&self, t: Node<'a>) -> Option<Vec<TrackRef<'a>>> {
        let tracks = self.tracks_of(t);
        (!tracks.is_empty() && tracks.iter().all(|r| r.node.name() == "playlist")).then_some(tracks)
    }

    /// The black background under the timeline: not an edit. Kdenlive plays a black `color`
    /// producer there, or a playlist of one, called `black_track`; Shotcut a playlist of one called
    /// `background`.
    fn is_background(&self, index: usize, n: Node<'a>) -> bool {
        let id = n.attribute("id");
        if id == Some("black_track") {
            return matches!(n.name(), "producer" | "chain" | "playlist");
        }
        if index != 0 || !(self.kdenlive || id == Some("background")) {
            return false;
        }
        match n.name() {
            "producer" | "chain" => is_black(n),
            "playlist" => {
                let mut entries = elements(n).filter(|e| e.name() == "entry").peekable();
                let mut black = HashSet::new();
                entries.peek().is_some()
                    && entries.all(|e| self.named(e).is_some_and(|p| black.contains(&p.id()) || is_black(p) && black.insert(p.id())))
            }
            _ => false,
        }
    }

    fn undefined_tracks(&mut self, root: Node<'a>) {
        for t in root.descendants().filter(|n| n.name() == "track") {
            if let Some(id) = t.attribute("producer")
                && !self.by_id.contains_key(id)
            {
                self.warn(format!("a track plays \"{id}\", which the document does not define: skipped"));
            }
        }
    }

    /// The timeline: a tractor, or a lone playlist.
    fn timeline(&self, root: Node<'a>) -> Option<Timeline<'a>> {
        let named = self.named(root);
        let playlist = |n: &Node<'a>| is_plain_playlist(*n);
        let plays = |n: &Node<'a>| self.is_timeline(*n);
        let mut node = named
            .filter(plays)
            .or_else(|| elements(root).filter(plays).last())
            .or_else(|| named.filter(playlist))
            .or_else(|| elements(root).filter(playlist).last())?;
        if node.name() == "playlist" {
            return Some(Timeline { node, outer: node, tracks: vec![TrackRef { node, hidden: Hidden::default() }] });
        }
        let outer = node;
        let mut seen = HashSet::from([node.id()]);
        let mut tracks = self.tracks_of(node);
        for _ in 0..MAX_DEPTH {
            let mut played = tracks.iter().enumerate().filter(|(i, t)| !self.is_background(*i, t.node)).map(|(_, t)| *t);
            let (Some(TrackRef { node: inner, hidden }), None) = (played.next(), played.next()) else { break };
            if inner.name() != "tractor" || self.track_playlists(inner).is_some() || !seen.insert(inner.id()) {
                break;
            }
            node = inner;
            tracks = self.tracks_of(node);
            tracks.iter_mut().for_each(|t| t.hidden = t.hidden.or(hidden));
        }
        Some(Timeline { node, outer, tracks })
    }

    /// Whether a top-level element can be the document's timeline.
    fn is_timeline(&self, n: Node<'a>) -> bool {
        n.name() == "tractor" || !self.kdenlive && is_plain_playlist(n)
    }

    /// Report the timelines the document has beside the one it plays. Those something else plays
    /// are part of that, or reported with the bin.
    fn other_timelines(&mut self, root: Node<'a>, played: Node<'a>) {
        let used: HashSet<&str> = root.descendants().filter_map(|n| n.attribute("producer")).collect();
        for t in elements(root).filter(|t| t.id() != played.id()) {
            if self.is_timeline(t) && !t.attribute("id").is_some_and(|id| used.contains(id)) {
                self.sequence_skipped(t);
            }
        }
    }

    fn sequence_skipped(&mut self, t: Node<'a>) {
        let name = &self.producer(t).name;
        self.warn(format!("sequence \"{name}\" was not imported: only the project's current timeline is"));
    }

    /// What an element of a playlist plays: the producer an entry names or has in it, or a producer
    /// in place of an entry.
    fn played(&self, e: Node<'a>) -> Option<Node<'a>> {
        match e.name() {
            "entry" => self.named(e).or_else(|| elements(e).find(|n| is_producer_like(*n))),
            "producer" | "chain" => Some(e),
            _ => None,
        }
    }

    /// The clips of the bin: the entries of the playlist `<mlt producer>` names.
    fn bin(&mut self, root: Node<'a>, timeline: &Timeline<'a>) {
        let Some(bin) = self.named(root).filter(|n| n.name() == "playlist") else { return };
        for e in elements(bin) {
            let Some(p) = self.played(e) else { continue };
            match p.name() {
                "producer" | "chain" => {
                    let name = &self.producer(p).name;
                    if let Source::Skipped(what) = self.source(p) {
                        self.warn(format!("{what} \"{name}\" in the bin was not imported"));
                    }
                }
                // Kdenlive keeps its sequences in the bin, the one on the timeline too
                "tractor" if p.id() != timeline.node.id() => self.sequence_skipped(p),
                _ => {}
            }
        }
    }

    fn sequence(&mut self, name: &str, settings: SequenceSettings, tracks: &[TrackRef<'a>]) {
        let id = self.b.reserve_sequence(name, settings.clone(), None);
        let mut read = Vec::new();
        for (i, t) in tracks.iter().enumerate() {
            if !self.is_background(i, t.node) {
                read.extend(self.track(t));
            }
        }
        let (video, mut audio): (Vec<ReadTrack>, Vec<ReadTrack>) = read.into_iter().partition(|t| t.kind == TrackKind::Video);
        // video from the bottom of the stack up; Kdenlive's audio from the track nearest the video
        if self.kdenlive {
            audio.reverse();
        }
        let mut seq = empty_sequence(settings);
        for rt in video.into_iter().chain(audio) {
            let kind = rt.kind;
            let mut name = rt.name;
            for (n, layer) in rt.layers.into_iter().enumerate() {
                let index = seq.tracks(kind).len();
                if index >= MAX_IMPORTED_TRACKS {
                    if n == 0 {
                        self.warn(format!("MLT {kind:?} tracks beyond {MAX_IMPORTED_TRACKS} were skipped"));
                    } else {
                        layer.values().for_each(|c| self.no_room(c));
                    }
                    continue;
                }
                let mut track = self.b.track(kind, index);
                if let Some(name) = name.take() {
                    track.name = name;
                }
                if n > 0 {
                    for c in layer.values() {
                        self.warn(format!("{}: put on {}", self.mix(c), track.name));
                    }
                }
                track.enabled = rt.enabled;
                track.locked = rt.locked;
                track.items = layer.into_values().collect();
                seq.tracks_mut(kind).push(track);
            }
        }
        self.link(&mut seq);
        self.b.ensure_tracks(&mut seq, TrackKind::Video, 1);
        self.b.ensure_tracks(&mut seq, TrackKind::Audio, 1);
        self.b.put_sequence(id, seq);
        self.b.top.push(id);
    }

    /// How the report names a clip that overlaps another on its track.
    fn mix(&self, c: &TrackItem) -> String {
        format!("clip \"{}\" at frame {} overlaps another on its track (a same-track mix)", c.name, self.rate.frame_at(c.start))
    }

    fn no_room(&mut self, c: &TrackItem) {
        self.warn(format!("{} and was skipped: no room within the {MAX_IMPORTED_TRACKS}-track import limit", self.mix(c)));
    }

    /// The timeline track of an MLT track, and one for its sound if it is a video track that plays it.
    fn track(&mut self, t: &TrackRef<'a>) -> Vec<ReadTrack> {
        if !self.spend(t.node) {
            return Vec::new();
        }
        let playlists = match t.node.name() {
            "playlist" => Some(vec![TrackRef { node: t.node, hidden: Hidden::default() }]),
            "tractor" => self.track_playlists(t.node),
            _ => None,
        };
        let Some(playlists) = playlists else {
            let what = if t.node.name() == "tractor" { "nested timeline" } else { "single clip" };
            let id = t.node.attribute("id").unwrap_or("");
            self.warn(format!("a track playing a {what} (\"{id}\") is not supported and was skipped"));
            return Vec::new();
        };
        if t.node.name() == "tractor" && !playlists.iter().all(|p| self.spend(p.node)) {
            return Vec::new();
        }
        let hides = |kind| t.hidden.hides(kind) || playlists.iter().all(|p| p.hidden.hides(kind));
        let nodes: Vec<Node<'a>> = std::iter::once(t.node).chain(playlists.iter().map(|p| p.node)).collect();
        let flag = |name: &str| nodes.iter().any(|n| filled(*n, name) == Some("1"));
        let audio = if self.kdenlive { flag("kdenlive:audio_track") } else { hides(TrackKind::Video) && !hides(TrackKind::Audio) };
        let kind = if audio { TrackKind::Audio } else { TrackKind::Video };
        let locked = flag("kdenlive:locked_track");
        let name = nodes.iter().find_map(|n| filled(*n, "kdenlive:track_name")).map(str::to_string);
        let mut read = vec![ReadTrack { kind, name, enabled: !hides(kind), locked, layers: vec![BTreeMap::new()] }];
        if !audio && !hides(TrackKind::Audio) {
            read.push(ReadTrack { kind: TrackKind::Audio, name: None, enabled: true, locked, layers: Vec::new() });
        }
        for p in &playlists {
            self.playlist(p, &mut read);
        }
        read.retain(|rt| !rt.layers.is_empty());
        read
    }

    /// Add a playlist's clips to its track. Where the track's sound has a track of its own, each
    /// gets the clips that play something there. What only this playlist hides of an enabled track
    /// is clips that are not enabled.
    fn playlist(&mut self, pl: &TrackRef<'a>, tracks: &mut [ReadTrack]) {
        let apart = tracks.len() > 1;
        let mut pos: i64 = 0;
        for c in elements(pl.node) {
            let entry = match c.name() {
                "blank" => {
                    match self.time(c, "length") {
                        Some(len) => pos = pos.saturating_add(len),
                        None => self.warn(format!("a blank at frame {pos} has no valid length and was ignored")),
                    }
                    None
                }
                "entry" | "producer" | "chain" => self.entry(c, self.played(c), &mut pos),
                _ => None,
            };
            if let Some(e) = entry {
                for rt in tracks.iter_mut().filter(|rt| !apart || e.media.plays(rt.kind)) {
                    let mut clip = self.b.clip(e.media.item, rt.kind, &e.name, e.start, e.duration, e.source_in);
                    clip.enabled = !(rt.enabled && pl.hidden.hides(rt.kind));
                    if let Some(clip) = rt.place(clip) {
                        self.no_room(&clip);
                    }
                }
            }
            if pos > self.max_frames {
                self.warn(format!("a track runs past {} days: the rest of it was skipped", MAX_SECONDS / 86_400));
                break;
            }
        }
    }

    /// What an entry at `pos` plays; `pos` moves past it. An entry that can't be imported leaves a
    /// gap of its length, if it has one.
    fn entry(&mut self, e: Node<'a>, target: Option<Node<'a>>, pos: &mut i64) -> Option<Entry> {
        let start = *pos;
        let played = target.map(|p| (p, self.producer(p)));
        let own = played.as_ref().map(|(_, p)| p);
        // a producer written in the entry has the entry's edit points
        let inside = target.filter(|p| elements(e).any(|n| n.id() == p.id()));
        let point = |name: &str| self.time(e, name).or_else(|| inside.and_then(|p| self.time(p, name)));
        let src_in = point("in").or_else(|| own.and_then(|p| p.first)).unwrap_or(0);
        let Some(src_out) = point("out").or_else(|| own.and_then(|p| p.last)) else {
            self.warn(format!("a clip at frame {start} has no out point and was skipped: the clips after it may start too early"));
            return None;
        };
        if src_out < src_in {
            self.warn(format!("a clip at frame {start} ends (out {src_out}) before it starts (in {src_in}) and was skipped"));
            return None;
        }
        for point in ["in", "out"] {
            if self.unreadable(e, point) {
                let name = own.map_or("", |p| &p.name);
                self.warn(format!("the {point} point of clip \"{name}\" at frame {start} can't be read: its media's own was used"));
            }
        }
        *pos = start.saturating_add(src_out.saturating_sub(src_in)).saturating_add(1);
        if *pos > self.max_frames {
            return None;
        }
        let Some((p, producer)) = played else {
            let id = e.attribute("producer").unwrap_or("");
            self.warn(format!("a clip at frame {start} plays \"{id}\", which the document does not define: left as a gap"));
            return None;
        };
        let name = producer.name.clone();
        if src_out > self.max_frames {
            self.warn(format!("clip \"{name}\" at frame {start} plays its media past {} days: left as a gap", MAX_SECONDS / 86_400));
            return None;
        }
        match self.source(p) {
            Source::Media(media) => {
                let start = self.rate.tick_of(start);
                Some(Entry { media, name, start, duration: self.rate.tick_of(*pos) - start, source_in: self.rate.tick_of(src_in) })
            }
            Source::Skipped(what) => {
                self.warn(format!("{what} \"{name}\" at frame {start} was not imported (left as a gap)"));
                None
            }
        }
    }

    fn producer(&mut self, p: Node<'a>) -> Rc<Producer> {
        if let Some(known) = self.producers.get(&p.id()) {
            return Rc::clone(known);
        }
        let own = |name: &str| self.time(p, name).filter(|_| !self.in_place.contains(&p.id()));
        let last = own("out").or_else(|| self.time(p, "length").and_then(|l| l.checked_sub(1)));
        let read = Rc::new(Producer { name: clip_name(p), first: own("in"), last });
        for name in ["in", "out", "length"] {
            if self.unreadable(p, name) {
                self.warn(format!("the \"{name}\" of \"{}\" can't be read and was ignored", read.name));
            }
        }
        self.producers.insert(p.id(), Rc::clone(&read));
        read
    }

    /// What a producer is, read once per producer.
    fn source(&mut self, p: Node<'a>) -> Source {
        if let Some(s) = self.sources.get(&p.id()) {
            return *s;
        }
        let s = self.read_source(p);
        self.sources.insert(p.id(), s);
        s
    }

    fn read_source(&mut self, p: Node<'a>) -> Source {
        if matches!(p.name(), "tractor" | "playlist") {
            return Source::Skipped("nested timeline");
        }
        let resource = filled(p, "resource").unwrap_or("");
        let duration = self.time(p, "length").filter(|l| (1..=self.max_frames).contains(l)).map(|l| self.rate.tick_of(l));
        let video = Some((self.size.0, self.size.1, self.rate));
        match filled(p, "mlt_service").unwrap_or("") {
            "kdenlivetitle" | "pango" | "qtext" => Source::Skipped("title clip"),
            // another MLT document, or whatever its resource names, played as a clip
            "xml" | "xml-nogl" | "xml-clip" | "consumer" => Source::Skipped("nested timeline"),
            "timewarp" => Source::Skipped("speed-changed clip (timewarp)"),
            "color" | "colour" => {
                let name = clip_name(p);
                let g = match parse_rgba(resource) {
                    Some(OPAQUE_BLACK) => Generator::BlackVideo,
                    Some(c) => Generator::ColorMatte { color: c.map(|b| f32::from(b) / 255.0) },
                    None => {
                        self.warn(format!("the colour \"{resource}\" of clip \"{name}\" is not understood: read as black"));
                        Generator::BlackVideo
                    }
                };
                let spec = MediaSpec { duration, video, ..Default::default() };
                let item = self.b.generator_media(&format!("color:{resource}"), &name, g, &spec, None);
                Source::Media(Media { item, picture: true, sound: false })
            }
            _ if resource.is_empty() => Source::Skipped("clip without a media file"),
            // MLT's placeholders for a producer defined elsewhere (`<tractor>`, `<producer>`)
            _ if resource.starts_with('<') => Source::Skipped("nested timeline"),
            _ => {
                let path = resolve_path(media_file(p).unwrap_or(resource), self.base_dir.as_deref());
                let kind = kind_from_ext(&path);
                let has = |stream: &str| filled(p, stream) != Some("-1");
                let spec = MediaSpec {
                    duration,
                    video: video.filter(|_| kind != MediaKind::AudioOnly && has("video_index")),
                    audio: (kind != MediaKind::Still && has("audio_index")).then_some((48_000, 2)),
                    start_tc: None,
                    kind: Some(kind),
                };
                let item = self.b.file_media(&format!("file:{path}"), file_name(&path), &path, &spec, None);
                // Another producer of the file may have played only its picture or only its sound.
                if let Some(m) = self.b.p.item_mut(item).and_then(|i| i.as_media_mut()) {
                    let info = media_info(file_name(&path), &spec);
                    m.info.video = m.info.video.take().or(info.video);
                    if m.info.audio_streams.is_empty() {
                        m.info.audio_streams = info.audio_streams;
                    }
                }
                Source::Media(Media { item, picture: spec.video.is_some(), sound: spec.audio.is_some() })
            }
        }
    }

    /// Link each video clip to the audio clip that plays the same media over the same time.
    fn link(&mut self, seq: &mut Sequence) {
        let key = |c: &TrackItem| (c.item, c.start, c.duration, c.source_in);
        let mut audio: HashMap<_, VecDeque<&mut TrackItem>> = HashMap::new();
        for c in seq.audio_tracks.iter_mut().flat_map(|t| &mut t.items) {
            audio.entry(key(c)).or_default().push_back(c);
        }
        for v in seq.video_tracks.iter_mut().flat_map(|t| &mut t.items) {
            if let Some(a) = audio.get_mut(&key(v)).and_then(VecDeque::pop_front) {
                v.link = Some(self.b.link_id());
                a.link = v.link;
            }
        }
    }

    /// Report what the document has that was not imported: transitions, effects, guides, clip
    /// markers and bin folders. (Skipped clips are reported where they are met.)
    fn report_skipped(&mut self, root: Node<'a>) {
        let (mut guides, mut marked_clips, mut folders) = (0usize, 0usize, 0usize);
        // The folders with clips in them: every project also has one for its sequences.
        let used: HashSet<&str> =
            root.descendants().filter(|n| matches!(n.name(), "producer" | "chain")).filter_map(|n| filled(n, "kdenlive:folderid")).collect();
        for n in root.descendants() {
            match n.name() {
                what @ ("filter" | "link" | "transition") => {
                    let service = filled(n, "mlt_service");
                    // `audiolevel` only measures the sound, for Kdenlive's meters
                    if prop(n, "internal_added").is_some() || service == Some("audiolevel") {
                        continue;
                    }
                    let name = filled(n, "kdenlive_id").or(service).unwrap_or("unnamed");
                    let what = if what == "transition" { what.to_string() } else { format!("effect ({what})") };
                    self.warn(format!("{what} \"{name}\" was not imported"));
                }
                "property" => {
                    let name = n.attribute("name").unwrap_or("");
                    let count = || serde_json::from_str::<Vec<serde::de::IgnoredAny>>(value(n)).map_or(0, |v| v.len());
                    if name.ends_with(".guides") {
                        // Kdenlive may keep the same guides on the document and on the sequence
                        guides = guides.max(count());
                    } else if name == "kdenlive:markers" && count() > 0 {
                        marked_clips += 1;
                    } else if let Some((_parent, id)) = name.strip_prefix("kdenlive:folder.").and_then(|f| f.rsplit_once('.'))
                        && used.contains(id)
                    {
                        folders += 1;
                    }
                }
                _ => {}
            }
        }
        if guides > 0 {
            self.warn(format!("{guides} timeline guide(s) were not imported"));
        }
        if marked_clips > 0 {
            self.warn(format!("the markers of {marked_clips} clip(s) were not imported"));
        }
        if folders > 0 {
            self.warn(format!("{folders} bin folder(s) were not imported: their clips are at the top of the project"));
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use craft_ui::testing::trial;

    #[trial]
    fn frame_counts() {
        assert_eq!(parse_time("0", FrameRate::FPS_25), Some(0));
        assert_eq!(parse_time(" 125 ", FrameRate::FPS_25), Some(125));
        assert_eq!(parse_time("2147483647", FrameRate::FPS_30), Some(2_147_483_647));
        for bad in ["", "-1", "+5", "1.5", "abc", "99999999999999999999999", "1e3"] {
            assert_eq!(parse_time(bad, FrameRate::FPS_25), None, "{bad:?}");
        }
    }

    #[trial]
    fn clock_values() {
        let r30 = FrameRate::FPS_30;
        assert_eq!(parse_time("00:00:01.000", r30), Some(30));
        // the producer out point of filmcraft#1089's snippet: 366.1 s at 30 fps
        assert_eq!(parse_time("00:06:06.100", r30), Some(10_983));
        assert_eq!(parse_time("01:00:00.000", FrameRate::FPS_25), Some(90_000));
        // MM:SS.mmm and a decimal comma (LC_NUMERIC other than C)
        assert_eq!(parse_time("01:02.500", FrameRate::FPS_24), Some(62 * 24 + 12));
        assert_eq!(parse_time("00:00:02,000", FrameRate::FPS_24), Some(48));
        // rounded to the nearest frame, also at NTSC rates
        assert_eq!(parse_time("00:00:01.001", FrameRate::FPS_29_97), Some(30));
        assert_eq!(parse_time("00:00:00.033", r30), Some(1));
        assert_eq!(parse_time("00:00:00.016", r30), Some(0));
        assert_eq!(parse_time("00:01:00.060", FrameRate::FPS_23_976), Some(1440));
        // half a frame is 0.01666… s: the tenth digit and later ones decide
        assert_eq!(parse_time("00:00:00.0166666666667", r30), Some(1));
        assert_eq!(parse_time("00:00:00.0166666666666", r30), Some(0));
        assert_eq!(parse_time(&format!("00:00:01.{}1", "0".repeat(60)), r30), Some(30));
        for bad in ["00:00:.5", "00:x0:01.000", "00:00:01.0a", "00:00:00:00.5", "1:2:3:4:5", "::", "-00:00:01.000"] {
            assert_eq!(parse_time(bad, r30), None, "{bad:?}");
        }
    }

    #[trial]
    fn smpte_timecode() {
        assert_eq!(parse_time("00:00:01:05", FrameRate::FPS_25), Some(30));
        assert_eq!(parse_time("01:00:00:00", FrameRate::FPS_24), Some(86_400));
        // drop-frame: 00:01:00;02 is the first label after the two dropped at the minute
        assert_eq!(parse_time("00:01:00;02", FrameRate::FPS_29_97), Some(1800));
        assert_eq!(parse_time("00:10:00;00", FrameRate::FPS_29_97), Some(17_982));
        // non-drop at the same rate counts every label
        assert_eq!(parse_time("00:01:00:02", FrameRate::FPS_29_97), Some(1802));
        assert_eq!(parse_time("00:00:01;xx", FrameRate::FPS_29_97), None);
    }

    #[trial]
    fn colours() {
        assert_eq!(parse_rgba("0xff0000ff"), Some([255, 0, 0, 255]));
        assert_eq!(parse_rgba("0x00ff00"), Some([0, 255, 0, 255]));
        assert_eq!(parse_rgba("#800000ff"), Some([0, 0, 255, 128]));
        assert_eq!(parse_rgba("#ffffff"), Some([255, 255, 255, 255]));
        assert_eq!(parse_rgba("black"), Some(OPAQUE_BLACK));
        for bad in ["", "0x", "0xfff", "#ggg000", "0x+f+f+f", "purple-ish", "0xé0"] {
            assert_eq!(parse_rgba(bad), None, "{bad:?}");
        }
    }
}
