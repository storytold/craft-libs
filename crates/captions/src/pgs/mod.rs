//! Blu-ray presentation graphics (PGS) subtitles: segments, display sets and `.sup` files.
//!
//! - [`read()`] decodes a `.sup` file into the shared [`BitmapTrack`] model: each display set's
//!   composition shows its objects (cropped, and clipped to their windows) from its time until
//!   the next display set; the palette's Y, Cr, Cb become RGB through a [`ColorMatrix`].
//!   [`read_sup`] splits a `.sup` file into [`TimedSegment`]s and [`decode_segments`] decodes
//!   segments from any source (a transport stream's PES packets, one segment each).
//! - [`write()`] encodes a [`BitmapTrack`] as a `.sup` file; [`encode_subtitles`] does the same
//!   from [`Subtitle`]s whose palettes are already Y, Cr, Cb, and [`to_sup`] frames segments.
//!   Each subtitle is an epoch of its own: at its start a composition, a window, a palette, its
//!   object and an end segment; at its end a composition without objects, the window and an end.
//! - [`pcs`], [`wds`], [`pds`], [`ods`] and [`end`] build segments, [`parse_segment`] reads one,
//!   and [`rle_encode`] / [`rle_decode`] code an object's palette indices.
//!
//! Interactive graphics (menus: interactive composition segments) are not read; their segments
//! are skipped.
//!
//! A clean-room implementation from public descriptions of the format: US 2009/0185789 A1 (the
//! segments, composition states, windows, palettes and objects, and their timing), the
//! description of the `.sup` format and its run-length coding published at
//! blog.thescorpius.com (2017, updated 2019), ITU-R BT.601-7 and BT.709-6 for the colours. The
//! segment encoder and the run-length codec come from DiscCraft (see the crate README).

mod decode;
mod rle;
mod segment;

pub use decode::decode_segments;
pub use rle::{rle_decode, rle_encode};
pub use segment::{
    Composition, CompositionObject, CompositionState, Crop, MAX_SEGMENT_BODY, ObjectFragment, PaletteEntry, Segment, Window, end, ods, parse_segment,
    pcs, pds, wds,
};

use crate::bitmap::{BitmapCue, BitmapTrack, Rgba, tick_from_90k, tick_to_90k, warn};
use crate::time::Tick;
use std::collections::HashMap;

/// What went wrong reading or writing presentation graphics.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    /// The data ends inside the named structure.
    #[error("truncated {0}")]
    Truncated(&'static str),
    /// The named field holds a value the format does not allow.
    #[error("invalid {0}")]
    Invalid(&'static str),
    /// The named structure is larger than the format or this crate's limits allow.
    #[error("{0} is too large")]
    TooLarge(&'static str),
}

/// `Result` alias for presentation graphics operations.
pub type Result<T> = std::result::Result<T, Error>;

/// A segment with its presentation and decoding times.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TimedSegment {
    pub pts: Tick,
    pub dts: Tick,
    /// The segment: type, length and body.
    pub data: Vec<u8>,
}

/// The matrix that turns a palette's Y, Cr, Cb (limited range) into RGB.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ColorMatrix {
    /// ITU-R BT.601, for standard definition video.
    Bt601,
    /// ITU-R BT.709, for high definition video.
    #[default]
    Bt709,
}

impl ColorMatrix {
    /// BT.709 for video taller than 576 lines, BT.601 otherwise.
    pub fn for_height(height: u16) -> ColorMatrix {
        if height > 576 { ColorMatrix::Bt709 } else { ColorMatrix::Bt601 }
    }

    /// The red and blue luma weights.
    fn weights(self) -> (f64, f64) {
        match self {
            ColorMatrix::Bt601 => (0.299, 0.114),
            ColorMatrix::Bt709 => (0.2126, 0.0722),
        }
    }
}

fn to_byte(v: f64) -> u8 {
    v.round().clamp(0.0, 255.0) as u8
}

impl PaletteEntry {
    /// The entry's colour, through `matrix`, with its alpha.
    pub fn to_rgba(self, matrix: ColorMatrix) -> Rgba {
        let (kr, kb) = matrix.weights();
        let y = (f64::from(self.y) - 16.0) / 219.0;
        let pb = (f64::from(self.cb) - 128.0) / 224.0;
        let pr = (f64::from(self.cr) - 128.0) / 224.0;
        let r = y + 2.0 * (1.0 - kr) * pr;
        let b = y + 2.0 * (1.0 - kb) * pb;
        let g = (y - kr * r - kb * b) / (1.0 - kr - kb);
        Rgba::new(to_byte(r * 255.0), to_byte(g * 255.0), to_byte(b * 255.0), self.alpha)
    }

    /// The entry `id` for `color`, through `matrix`.
    pub fn from_rgba(id: u8, color: Rgba, matrix: ColorMatrix) -> PaletteEntry {
        let (kr, kb) = matrix.weights();
        let (r, g, b) = (f64::from(color.r) / 255.0, f64::from(color.g) / 255.0, f64::from(color.b) / 255.0);
        let y = kr * r + (1.0 - kr - kb) * g + kb * b;
        let pb = (b - y) / (2.0 * (1.0 - kb));
        let pr = (r - y) / (2.0 * (1.0 - kr));
        PaletteEntry { id, y: to_byte(16.0 + 219.0 * y), cr: to_byte(128.0 + 224.0 * pr), cb: to_byte(128.0 + 224.0 * pb), alpha: color.a }
    }
}

/// One subtitle for [`encode_subtitles`]: a picture of palette indices shown from `start` to
/// `end`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Subtitle {
    pub start: Tick,
    /// `None`: shown until the next subtitle (or for good, for the last).
    pub end: Option<Tick>,
    pub x: u16,
    pub y: u16,
    pub width: u16,
    pub height: u16,
    /// Palette entry ids, row by row.
    pub pixels: Vec<u8>,
    /// The entries the picture uses.
    pub palette: Vec<PaletteEntry>,
    /// Shown even when the viewer has turned subtitles off.
    pub forced: bool,
}

/// Encodes subtitles as display sets on a `video_width × video_height` frame: at each start an
/// epoch start composition (object 0 in window 0, the picture's rectangle), the window, palette
/// 0, the object and an end segment; at each end a composition without objects, the window and
/// an end segment. Composition numbers count up by one per display set. Every segment's DTS is
/// its PTS. Subtitles must be in time order and not overlap, and lie inside the frame.
pub fn encode_subtitles(subtitles: &[Subtitle], video_width: u16, video_height: u16) -> Result<Vec<TimedSegment>> {
    let mut out = Vec::new();
    let mut previous_end: Option<Tick> = None;
    let mut number = 0u16;
    for sub in subtitles {
        if sub.end.is_some_and(|end| end < sub.start) {
            return Err(Error::Invalid("subtitle ends before it starts"));
        }
        if previous_end.is_some_and(|end| sub.start < end) {
            return Err(Error::Invalid("subtitles overlap"));
        }
        if u32::from(sub.x) + u32::from(sub.width) > u32::from(video_width) || u32::from(sub.y) + u32::from(sub.height) > u32::from(video_height) {
            return Err(Error::Invalid("subtitle outside the video frame"));
        }
        let window = Window { id: 0, x: sub.x, y: sub.y, width: sub.width, height: sub.height };
        let object = CompositionObject { object_id: 0, window_id: 0, x: sub.x, y: sub.y, forced: sub.forced, crop: None };
        let show = Composition {
            width: video_width,
            height: video_height,
            number,
            state: CompositionState::EpochStart,
            palette_update: false,
            palette_id: 0,
            objects: vec![object],
        };
        let mut segments = vec![pcs(&show)?, wds(&[window])?, pds(0, 0, &sub.palette)?];
        segments.extend(ods(0, 0, sub.width, sub.height, &rle_encode(sub.width, sub.height, &sub.pixels)?)?);
        segments.push(end());
        out.extend(segments.into_iter().map(|data| TimedSegment { pts: sub.start, dts: sub.start, data }));
        number = number.wrapping_add(1);
        if let Some(end_time) = sub.end {
            let clear = Composition { number, state: CompositionState::Normal, objects: Vec::new(), ..show };
            for data in [pcs(&clear)?, wds(&[window])?, end()] {
                out.push(TimedSegment { pts: end_time, dts: end_time, data });
            }
            number = number.wrapping_add(1);
        }
        previous_end = Some(sub.end.unwrap_or(sub.start));
    }
    Ok(out)
}

/// Frames segments as a `.sup` file: `PG`, then the PTS and DTS as 32-bit 90 kHz counts (wrapping
/// as the field does), then the segment.
pub fn to_sup(segments: &[TimedSegment]) -> Vec<u8> {
    let mut out = Vec::with_capacity(segments.iter().map(|s| 10 + s.data.len()).sum());
    for s in segments {
        out.extend_from_slice(b"PG");
        out.extend_from_slice(&(tick_to_90k(s.pts) as u32).to_be_bytes());
        out.extend_from_slice(&(tick_to_90k(s.dts) as u32).to_be_bytes());
        out.extend_from_slice(&s.data);
    }
    out
}

/// Splits a `.sup` file into its segments. A 32-bit time that drops by more than half its range
/// is taken to have wrapped. Reading stops, with a warning, at bytes that are not a segment.
pub fn read_sup(data: &[u8]) -> Result<(Vec<TimedSegment>, Vec<String>)> {
    if data.len() > crate::MAX_INPUT {
        return Err(Error::TooLarge("subtitle file"));
    }
    let mut segments = Vec::new();
    let mut warnings = Vec::new();
    let (mut pts_clock, mut dts_clock) = (Clock::default(), Clock::default());
    let mut pos = 0;
    while pos < data.len() {
        let Some(header) = data.get(pos..pos + 13).filter(|h| h.starts_with(b"PG")) else {
            warn(&mut warnings, || format!("byte {pos}: not a segment; the rest of the file was skipped"));
            break;
        };
        let field = |at: usize| u32::from_be_bytes([header[at], header[at + 1], header[at + 2], header[at + 3]]);
        let length = usize::from(u16::from_be_bytes([header[11], header[12]]));
        let Some(segment) = data.get(pos + 10..pos + 13 + length) else {
            warn(&mut warnings, || format!("byte {pos}: the segment is cut off"));
            break;
        };
        segments.push(TimedSegment { pts: pts_clock.continued(field(2)), dts: dts_clock.continued(field(6)), data: segment.to_vec() });
        pos += 13 + length;
    }
    Ok((segments, warnings))
}

#[derive(Default)]
struct Clock {
    last: Option<i64>,
    offset: i64,
}

impl Clock {
    /// `raw` after the wraps seen so far.
    fn continued(&mut self, raw: u32) -> Tick {
        let raw = i64::from(raw);
        if let Some(last) = self.last
            && last - raw > 1 << 31
        {
            self.offset += 1 << 32;
        }
        self.last = Some(raw);
        tick_from_90k(raw + self.offset)
    }
}

/// Reads a `.sup` file into bitmap cues, with the palette colours through BT.709 for video
/// taller than 576 lines and BT.601 otherwise.
pub fn read(data: &[u8]) -> Result<BitmapTrack> {
    read_with(data, None)
}

/// [`read`] with the colour matrix given (`None` picks it by the video height).
pub fn read_with(data: &[u8], matrix: Option<ColorMatrix>) -> Result<BitmapTrack> {
    let (segments, mut warnings) = read_sup(data)?;
    let mut track = decode_segments(&segments, matrix);
    for w in std::mem::take(&mut track.warnings) {
        warn(&mut warnings, || w);
    }
    track.warnings = warnings;
    Ok(track)
}

/// Encodes a bitmap track as a `.sup` file on its frame, through [`encode_subtitles`]: a cue's
/// pictures become one object (their bounding box, on a transparent background, the pictures
/// drawn over one another in order) whose palette is theirs joined, plus a colour for each blend
/// of a translucent pixel over a visible one, at most 255 colours in all; the colours go to Y,
/// Cr, Cb through `matrix` (`None`: by the track's height, as [`read`] does). Cues without
/// pictures are left out.
pub fn write(track: &BitmapTrack, matrix: Option<ColorMatrix>) -> Result<Vec<u8>> {
    let matrix = matrix.unwrap_or_else(|| ColorMatrix::for_height(track.height));
    let subtitles: Vec<Subtitle> = track.cues.iter().filter(|c| !c.bitmaps.is_empty()).map(|c| subtitle(c, matrix)).collect::<Result<_>>()?;
    Ok(to_sup(&encode_subtitles(&subtitles, track.width, track.height)?))
}

/// One cue's pictures as one paletted picture.
fn subtitle(cue: &BitmapCue, matrix: ColorMatrix) -> Result<Subtitle> {
    let left = cue.bitmaps.iter().map(|b| b.x).min().unwrap_or(0);
    let top = cue.bitmaps.iter().map(|b| b.y).min().unwrap_or(0);
    let right = cue.bitmaps.iter().map(|b| u32::from(b.x) + u32::from(b.width)).max().unwrap_or(0);
    let bottom = cue.bitmaps.iter().map(|b| u32::from(b.y) + u32::from(b.height)).max().unwrap_or(0);
    let width = u16::try_from(right - u32::from(left)).map_err(|_| Error::TooLarge("picture"))?;
    let height = u16::try_from(bottom - u32::from(top)).map_err(|_| Error::TooLarge("picture"))?;
    if usize::from(width) * usize::from(height) > crate::bitmap::MAX_BITMAP_PIXELS {
        return Err(Error::TooLarge("picture"));
    }
    let single = cue.bitmaps.len() == 1;
    // One picture keeps its indices; several share a palette after a transparent entry 0.
    let mut palette: Vec<Rgba> = if single { Vec::new() } else { vec![Rgba::TRANSPARENT] };
    // The entries added for blends of one picture's pixels over another's, by colour.
    let mut blends: HashMap<Rgba, u8> = HashMap::new();
    let mut pixels = vec![0u8; usize::from(width) * usize::from(height)];
    for b in &cue.bitmaps {
        let base = palette.len();
        let used = b.pixels.iter().copied().max().map_or(0, |m| usize::from(m) + 1).max(b.palette.len());
        if base + used > 256 {
            return Err(Error::TooLarge("palette"));
        }
        palette.extend((0..used).map(|i| b.palette.get(i).copied().unwrap_or(Rgba::TRANSPARENT)));
        let (w, dx, dy) = (usize::from(b.width), usize::from(b.x - left), usize::from(b.y - top));
        for (row, line) in b.pixels.chunks(w.max(1)).take(usize::from(b.height)).enumerate() {
            let start = (dy + row) * usize::from(width) + dx;
            if let Some(out) = pixels.get_mut(start..start + line.len()) {
                for (o, &p) in out.iter_mut().zip(line) {
                    let index = base + usize::from(p);
                    *o = if single { index as u8 } else { draw(&mut palette, &mut blends, index, *o)? };
                }
            }
        }
    }
    let palette = palette.iter().enumerate().map(|(i, &c)| PaletteEntry::from_rgba(i as u8, c, matrix)).collect();
    Ok(Subtitle { start: cue.start, end: cue.end, x: left, y: top, width, height, pixels, palette, forced: cue.forced })
}

/// The entry for the colour at `index` drawn over the colour at `under`: `index` where it covers
/// what is under it, `under` where it is transparent, and otherwise an entry for their blend,
/// added to `palette` the first time.
fn draw(palette: &mut Vec<Rgba>, blends: &mut HashMap<Rgba, u8>, index: usize, under: u8) -> Result<u8> {
    let color = |i: usize| palette.get(i).copied().unwrap_or(Rgba::TRANSPARENT);
    let (top, bottom) = (color(index), color(usize::from(under)));
    let drawn = over(top, bottom);
    if drawn == top {
        return Ok(index as u8);
    }
    if drawn == bottom {
        return Ok(under);
    }
    if let Some(&entry) = blends.get(&drawn) {
        return Ok(entry);
    }
    let entry = u8::try_from(palette.len()).map_err(|_| Error::TooLarge("palette"))?;
    palette.push(drawn);
    blends.insert(drawn, entry);
    Ok(entry)
}

/// `top` drawn over `bottom`, both with straight alpha (Porter and Duff's "over", 1984).
fn over(top: Rgba, bottom: Rgba) -> Rgba {
    if top.a == 255 || bottom.a == 0 {
        return top;
    }
    if top.a == 0 {
        return bottom;
    }
    // Each colour weighted by its share of the result's alpha, in 255ths.
    let top_share = u32::from(top.a) * 255;
    let bottom_share = u32::from(bottom.a) * (255 - u32::from(top.a));
    let total = top_share + bottom_share;
    let mix = |t: u8, b: u8| ((u32::from(t) * top_share + u32::from(b) * bottom_share + total / 2) / total) as u8;
    Rgba::new(mix(top.r, bottom.r), mix(top.g, bottom.g), mix(top.b, bottom.b), ((total + 127) / 255) as u8)
}
