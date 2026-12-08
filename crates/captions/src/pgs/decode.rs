//! Display sets to bitmap cues.

use super::segment::{Composition, CompositionState, ObjectFragment, PaletteEntry, Segment, Window, parse_segment};
use super::{ColorMatrix, TimedSegment};
use crate::bitmap::{Bitmap, BitmapCue, BitmapTrack, MAX_BITMAP_PIXELS, MAX_TRACK_PIXELS, Rgba, close_open_ends, warn};
use crate::time::Tick;
use std::collections::BTreeMap;

/// The most pixels of decoded objects one epoch keeps (64 Mi; a player's object buffer holds far
/// fewer); an object past it is skipped with a warning.
const MAX_EPOCH_PIXELS: usize = 1 << 26;

/// A decoded object: its size and palette indices.
struct Object {
    width: u16,
    height: u16,
    pixels: Vec<u8>,
}

/// An object whose fragments are still arriving.
struct Pending {
    width: u16,
    height: u16,
    data: Vec<u8>,
}

#[derive(Default)]
struct Epoch {
    objects: BTreeMap<u16, Object>,
    /// The pixels of `objects`.
    pixels: usize,
    pending: BTreeMap<u16, Pending>,
    palettes: BTreeMap<u8, Vec<Option<PaletteEntry>>>,
    windows: BTreeMap<u8, Window>,
}

struct Decoder {
    matrix: Option<ColorMatrix>,
    track: BitmapTrack,
    epoch: Epoch,
    /// The composition of the display set being read, and its time.
    composition: Option<(Tick, Composition)>,
    budget: Budget,
}

/// The bytes the track's cues hold so far (a byte per pixel, plus each bitmap's palette and
/// record), against [`MAX_TRACK_PIXELS`].
#[derive(Default)]
struct Budget {
    pixels: usize,
    full: bool,
}

impl Budget {
    /// Counts `pixels`; false (with a warning, once) past the limit.
    fn spend(&mut self, pixels: usize, warnings: &mut Vec<String>) -> bool {
        self.pixels = self.pixels.saturating_add(pixels);
        if self.pixels > MAX_TRACK_PIXELS && !self.full {
            self.full = true;
            warn(warnings, || format!("more than {MAX_TRACK_PIXELS} pixels: the rest of the stream was skipped"));
        }
        !self.full
    }
}

/// Decodes the display sets of a presentation graphics stream into cues: each display set's
/// composition shows its objects from its time until the next display set. `matrix` converts the
/// palettes to RGB; `None` picks BT.709 for video taller than 576 lines and BT.601 otherwise.
pub fn decode_segments(segments: &[TimedSegment], matrix: Option<ColorMatrix>) -> BitmapTrack {
    let mut d = Decoder { matrix, track: BitmapTrack::default(), epoch: Epoch::default(), composition: None, budget: Budget::default() };
    for (i, segment) in segments.iter().enumerate() {
        if d.budget.full {
            break;
        }
        match parse_segment(&segment.data) {
            Ok(s) => d.segment(segment.pts, s),
            Err(e) => warn(&mut d.track.warnings, || format!("segment {i} was skipped: {e}")),
        }
    }
    if d.composition.is_some() {
        warn(&mut d.track.warnings, || "the last display set has no end segment".into());
        d.show();
    }
    d.track.cues.sort_by_key(|c| c.start);
    close_open_ends(&mut d.track.cues);
    d.track
}

impl Decoder {
    fn segment(&mut self, pts: Tick, segment: Segment) {
        match segment {
            Segment::Composition(c) => {
                if self.composition.is_some() {
                    warn(&mut self.track.warnings, || "a display set has no end segment".into());
                    self.show();
                }
                if self.track.width == 0 && self.track.height == 0 {
                    (self.track.width, self.track.height) = (c.width, c.height);
                }
                if c.state == CompositionState::EpochStart {
                    self.epoch = Epoch::default();
                }
                self.composition = Some((pts, c));
            }
            Segment::Windows(windows) => {
                for w in windows {
                    self.epoch.windows.insert(w.id, w);
                }
            }
            Segment::Palette { id, entries, .. } => {
                let palette = self.epoch.palettes.entry(id).or_insert_with(|| vec![None; 256]);
                for e in entries {
                    if let Some(slot) = palette.get_mut(usize::from(e.id)) {
                        *slot = Some(e);
                    }
                }
            }
            Segment::Object(fragment) => self.object(fragment),
            Segment::End => self.show(),
            Segment::Other(_) => {}
        }
    }

    fn object(&mut self, fragment: ObjectFragment) {
        let ObjectFragment { id, first, last, size, data, .. } = fragment;
        if first {
            let (width, height) = size.unwrap_or_default();
            self.epoch.pending.insert(id, Pending { width, height, data });
        } else if let Some(p) = self.epoch.pending.get_mut(&id) {
            p.data.extend_from_slice(&data);
        } else {
            warn(&mut self.track.warnings, || format!("object {id}: a fragment without its first one was skipped"));
            return;
        }
        if !last {
            return;
        }
        let Some(p) = self.epoch.pending.remove(&id) else { return };
        // A redefined object replaces the old one.
        let replaced = self.epoch.objects.remove(&id).map_or(0, |o| o.pixels.len());
        self.epoch.pixels -= replaced;
        let count = usize::from(p.width) * usize::from(p.height);
        // Saturating: 65535 × 65535 alone nearly fills a 32-bit `usize`.
        if self.epoch.pixels.saturating_add(count) > MAX_EPOCH_PIXELS {
            warn(&mut self.track.warnings, || format!("object {id} was skipped: the epoch's objects hold more than {MAX_EPOCH_PIXELS} pixels"));
            return;
        }
        match super::rle::rle_decode(p.width, p.height, &p.data) {
            Ok(pixels) => {
                self.epoch.pixels += pixels.len();
                self.epoch.objects.insert(id, Object { width: p.width, height: p.height, pixels });
            }
            Err(e) => warn(&mut self.track.warnings, || format!("object {id} was skipped: {e}")),
        }
    }

    /// Ends the display set: the previous cue ends at its time, and its objects make a new cue.
    fn show(&mut self) {
        let Some((pts, composition)) = self.composition.take() else { return };
        if let Some(last) = self.track.cues.last_mut()
            && last.end.is_none_or(|end| end > pts)
        {
            last.end = Some(pts.max(last.start));
        }
        if composition.objects.is_empty() {
            return;
        }
        let matrix = self.matrix.unwrap_or_else(|| ColorMatrix::for_height(composition.height));
        let palette: Vec<Rgba> = match self.epoch.palettes.get(&composition.palette_id) {
            Some(entries) => entries.iter().map(|e| e.map_or(Rgba::TRANSPARENT, |e| e.to_rgba(matrix))).collect(),
            None => {
                warn(&mut self.track.warnings, || format!("palette {} is not defined", composition.palette_id));
                Vec::new()
            }
        };
        let mut bitmaps = Vec::new();
        for placed in &composition.objects {
            let Some(object) = self.epoch.objects.get(&placed.object_id) else {
                warn(&mut self.track.warnings, || format!("object {} is not defined", placed.object_id));
                continue;
            };
            // The part of the object shown, in object coordinates, and where it goes on the frame.
            let crop = placed.crop.unwrap_or(super::Crop { x: 0, y: 0, width: object.width, height: object.height });
            let mut left = i64::from(crop.x);
            let mut top = i64::from(crop.y);
            let mut right = (left + i64::from(crop.width)).min(i64::from(object.width));
            let mut bottom = (top + i64::from(crop.height)).min(i64::from(object.height));
            let (dx, dy) = (i64::from(placed.x) - left, i64::from(placed.y) - top);
            if let Some(w) = self.epoch.windows.get(&placed.window_id) {
                left = left.max(i64::from(w.x) - dx);
                top = top.max(i64::from(w.y) - dy);
                right = right.min(i64::from(w.x) + i64::from(w.width) - dx);
                bottom = bottom.min(i64::from(w.y) + i64::from(w.height) - dy);
            }
            if left >= right || top >= bottom {
                continue;
            }
            let (width, height) = ((right - left) as u16, (bottom - top) as u16);
            let count = usize::from(width) * usize::from(height);
            // A bitmap also holds a copy of the palette, which the many small pictures of a hostile
            // stream would otherwise keep for free.
            let held = count + palette.len() * std::mem::size_of::<Rgba>() + std::mem::size_of::<Bitmap>();
            if count > MAX_BITMAP_PIXELS || !self.budget.spend(held, &mut self.track.warnings) {
                break;
            }
            let mut pixels = Vec::with_capacity(usize::from(width) * usize::from(height));
            for row in top..bottom {
                let start = row as usize * usize::from(object.width) + left as usize;
                pixels.extend_from_slice(object.pixels.get(start..start + usize::from(width)).unwrap_or_default());
            }
            bitmaps.push(Bitmap { x: (left + dx) as u16, y: (top + dy) as u16, width, height, pixels, palette: palette.clone() });
        }
        if bitmaps.is_empty() {
            return;
        }
        let forced = composition.objects.iter().any(|o| o.forced);
        // A display set that repeats what is shown (an acquisition point) continues its cue.
        if let Some(last) = self.track.cues.last_mut()
            && last.end == Some(pts)
            && last.forced == forced
            && last.bitmaps == bitmaps
        {
            last.end = None;
            return;
        }
        self.track.cues.push(BitmapCue { start: pts, end: None, forced, bitmaps });
    }
}
