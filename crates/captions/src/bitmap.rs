//! Bitmap subtitles: paletted pictures placed on the video frame for a time.
//!
//! The model the disc subtitle formats decode into: `vobsub` (DVD subpictures) and `pgs` (Blu-ray
//! presentation graphics).
//! A [`BitmapTrack`] holds [`BitmapCue`]s in time order; each cue shows one or more [`Bitmap`]s,
//! each an indexed picture with its own palette of straight (not premultiplied) [`Rgba`] colours,
//! at a position on a frame of the track's size. Times are exact [`Tick`]s, as text cues' are.

use crate::time::Tick;

/// The most pixels one [`Bitmap`] holds (4096 × 4096): larger pictures are refused.
pub const MAX_BITMAP_PIXELS: usize = 4096 * 4096;

/// The most pixels a reader puts in one track's cues, all bitmaps together (about a gigabyte of
/// palette indices); it stops there with a warning.
pub const MAX_TRACK_PIXELS: usize = 1 << 30;

/// A colour with straight (not premultiplied) alpha; alpha 0 is transparent, 255 opaque.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Rgba {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Rgba {
    /// Fully transparent black.
    pub const TRANSPARENT: Rgba = Rgba { r: 0, g: 0, b: 0, a: 0 };

    pub const fn new(r: u8, g: u8, b: u8, a: u8) -> Rgba {
        Rgba { r, g, b, a }
    }
}

/// An indexed picture placed on the video frame.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Bitmap {
    /// Left edge on the video frame, in pixels.
    pub x: u16,
    /// Top edge on the video frame, in pixels.
    pub y: u16,
    pub width: u16,
    pub height: u16,
    /// Palette indices, row by row: `width × height` of them.
    pub pixels: Vec<u8>,
    /// The colours the indices name. An index past its end is transparent.
    pub palette: Vec<Rgba>,
}

impl Bitmap {
    /// The colour of the pixel at `column`, `row` of the picture (not of the frame), or `None`
    /// outside it.
    pub fn color(&self, column: u16, row: u16) -> Option<Rgba> {
        if column >= self.width || row >= self.height {
            return None;
        }
        let i = usize::from(row).checked_mul(usize::from(self.width))?.checked_add(usize::from(column))?;
        let index = *self.pixels.get(i)?;
        Some(self.palette.get(usize::from(index)).copied().unwrap_or(Rgba::TRANSPARENT))
    }

    /// The picture as straight RGBA bytes, row by row (`width × height × 4` of them), or `None`
    /// for a picture over [`MAX_BITMAP_PIXELS`]. Missing pixels and indices past the palette are
    /// transparent.
    pub fn to_rgba(&self) -> Option<Vec<u8>> {
        let count = usize::from(self.width) * usize::from(self.height);
        if count > MAX_BITMAP_PIXELS {
            return None;
        }
        let mut out = Vec::with_capacity(count * 4);
        for i in 0..count {
            let c = self.pixels.get(i).and_then(|&p| self.palette.get(usize::from(p))).copied().unwrap_or(Rgba::TRANSPARENT);
            out.extend_from_slice(&[c.r, c.g, c.b, c.a]);
        }
        Some(out)
    }

    /// Whether the picture lies inside a `width × height` frame.
    pub fn fits(&self, width: u16, height: u16) -> bool {
        u32::from(self.x) + u32::from(self.width) <= u32::from(width) && u32::from(self.y) + u32::from(self.height) <= u32::from(height)
    }
}

/// One bitmap subtitle: its pictures, shown from `start` until `end`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BitmapCue {
    pub start: Tick,
    /// When the pictures go away; `None` when the stream does not say (the last cue of a stream
    /// without a stop or a clearing update). A cue followed by another always has one.
    pub end: Option<Tick>,
    /// Shown even when the viewer has turned subtitles off (a DVD subpicture's forced start, a
    /// Blu-ray composition with a forced object).
    pub forced: bool,
    /// The pictures, drawn in order.
    pub bitmaps: Vec<Bitmap>,
}

/// A decoded bitmap subtitle track.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BitmapTrack {
    /// The video frame the pictures are placed on, in pixels.
    pub width: u16,
    pub height: u16,
    /// The cues, in time order.
    pub cues: Vec<BitmapCue>,
    /// ISO 639 language code, when the file names one.
    pub language: Option<String>,
    /// Non-fatal problems found while reading (skipped units, ignored settings…), at most a
    /// thousand.
    pub warnings: Vec<String>,
}

/// The most warnings a reader keeps; past it, one more says that the rest were dropped.
pub(crate) const MAX_WARNINGS: usize = 1000;

/// Adds a warning, keeping at most [`MAX_WARNINGS`] of them.
pub(crate) fn warn(warnings: &mut Vec<String>, message: impl FnOnce() -> String) {
    match warnings.len() {
        n if n < MAX_WARNINGS => warnings.push(message()),
        MAX_WARNINGS => warnings.push("more warnings were not kept".into()),
        _ => {}
    }
}

/// A count of 90 kHz clock units (MPEG presentation time stamps) as a time.
pub(crate) fn tick_from_90k(units: i64) -> Tick {
    Tick::from_units(units, 90_000)
}

/// A time as 90 kHz units, to the nearest unit.
pub(crate) fn tick_to_90k(t: Tick) -> i64 {
    t.to_rational_round(1, 90_000)
}

/// Gives each cue without an end the start of the next cue; a later picture replaces an earlier
/// one in both formats.
pub(crate) fn close_open_ends(cues: &mut [BitmapCue]) {
    let starts: Vec<Tick> = cues.iter().map(|c| c.start).collect();
    for (i, cue) in cues.iter_mut().enumerate() {
        if let Some(&next) = starts.get(i + 1) {
            match cue.end {
                None => cue.end = Some(next.max(cue.start)),
                Some(end) if end > next => cue.end = Some(next.max(cue.start)),
                Some(_) => {}
            }
        }
    }
}
