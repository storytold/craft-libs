//! DVD subtitles: subpicture units, and the VobSub `.idx` / `.sub` pair.
//!
//! - [`decode_spu`] and [`encode_spu`] read and write one subpicture unit ([`Spu`]): a 2-bit
//!   run-length coded picture in two fields, the four palette entries and contrasts its pixel
//!   values use, its display area, and the display control sequences that start (or force) and
//!   stop it.
//! - [`parse_idx`] reads the `.idx` text index ([`Idx`]: frame size, the sixteen-colour palette,
//!   language streams and each unit's time and position); [`scan_sub`] finds the units in the
//!   `.sub` program stream (or any DVD program stream) and [`write_sub`] writes one.
//! - [`read_pair`] and [`write_pair`] do both halves at once ([`VobSub`]), and
//!   [`VobSub::track`] turns a stream into the shared [`BitmapTrack`] model: one cue per unit,
//!   its picture's four colours taken from the palette and its contrast as alpha.
//!
//! Units with per-pixel colour and contrast changes (`CHG_COLCON`) are not decoded; the pair
//! reader skips them with a warning. Nonzero `time offset`, `delay` and `org` settings in a
//! `.idx` are not applied (also with a warning).
//!
//! A clean-room implementation from public descriptions of the format: the subpicture unit's
//! layout and run-length coding as US 5,721,720 and US 5,758,007 describe them (and its even
//! size as US 6,070,236 does), MPUCoder's DVD-Video information pages, ITU-T H.222.0 | ISO/IEC
//! 13818-1 for the program stream, and the Matroska codec specifications (`S_VOBSUB`) for the
//! pairing of the two files. The unit encoder and decoder come from DiscCraft (see the crate
//! README).

mod idx;
mod ps;
mod spu;

pub use idx::{Idx, IdxEntry, IdxStream, parse_idx};
pub use ps::{SubUnit, scan_sub, write_sub};
pub use spu::{MAX_ENCODED_SIZE, Spu, decode_spu, encode_spu};

use crate::bitmap::{Bitmap, BitmapCue, BitmapTrack, MAX_TRACK_PIXELS, Rgba, close_open_ends, warn};
use crate::time::Tick;
use std::collections::BTreeSet;
use std::ops::Bound;

/// What went wrong reading or writing DVD subtitles.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    /// The data ends inside the named structure.
    #[error("truncated {0}")]
    Truncated(&'static str),
    /// The named field holds a value the format does not allow.
    #[error("invalid {0}")]
    Invalid(&'static str),
    /// The data uses a feature this crate does not decode.
    #[error("unsupported: {0}")]
    Unsupported(&'static str),
    /// The named structure is larger than the format or this crate's limits allow.
    #[error("{0} is too large")]
    TooLarge(&'static str),
    /// A `.idx` line that does not parse.
    #[error("line {line}: {msg}")]
    Syntax { line: usize, msg: String },
}

/// `Result` alias for DVD subtitle operations.
pub type Result<T> = std::result::Result<T, Error>;

/// 90 kHz clock units per delay unit of a control sequence.
const DELAY_UNIT: i64 = 1024;

/// A control sequence delay (units of 1024 / 90 000 s) as a time.
pub fn delay_to_tick(delay: u16) -> Tick {
    Tick::from_units(i64::from(delay) * DELAY_UNIT, 90_000)
}

/// A time as a control sequence delay, to the nearest unit, saturating at the 16-bit field.
pub fn tick_to_delay(t: Tick) -> u16 {
    let units = t.max(Tick::ZERO).to_rational_round(DELAY_UNIT, 90_000);
    u16::try_from(units).unwrap_or(u16::MAX)
}

/// A subpicture unit and its presentation time.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SubPicture {
    pub time: Tick,
    pub spu: Spu,
}

/// One language stream of a VobSub pair.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct VobSubStream {
    /// The language code (`en`), or empty.
    pub language: String,
    /// The subpicture stream number in the `.sub` file, 0 to 31.
    pub index: u8,
    /// The units, in `.idx` order (written in time order).
    pub pictures: Vec<SubPicture>,
}

/// A VobSub pair, decoded to its subpicture units.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct VobSub {
    /// The frame the pictures are placed on.
    pub width: u16,
    pub height: u16,
    /// The sixteen colours the units' colour entries name, as red, green, blue.
    pub palette: [[u8; 3]; 16],
    pub streams: Vec<VobSubStream>,
    /// Units that were skipped, settings that were not applied.
    pub warnings: Vec<String>,
}

impl Spu {
    /// The picture in the shared model: four palette entries, one per pixel value, each the
    /// palette colour of [`Spu::colors`] with [`Spu::contrast`] as alpha (0 to 15 as 0 to 255).
    pub fn bitmap(&self, palette: &[[u8; 3]; 16]) -> Bitmap {
        let colors = self.colors.iter().zip(self.contrast).map(|(&entry, contrast)| {
            let [r, g, b] = palette.get(usize::from(entry)).copied().unwrap_or_default();
            Rgba::new(r, g, b, contrast.min(15) * 17)
        });
        Bitmap { x: self.x, y: self.y, width: self.width, height: self.height, pixels: self.pixels.clone(), palette: colors.collect() }
    }
}

impl VobSub {
    /// Stream `stream` in the shared bitmap model: a cue per unit from its time plus the unit's
    /// start delay to its time plus its stop delay. A unit without a stop lasts until the next
    /// one; the last such unit has no end. `None` when there is no such stream.
    pub fn track(&self, stream: usize) -> Option<BitmapTrack> {
        let s = self.streams.get(stream)?;
        let mut cues: Vec<BitmapCue> = s
            .pictures
            .iter()
            .map(|p| BitmapCue {
                start: p.time + delay_to_tick(p.spu.start),
                end: p.spu.stop.map(|stop| p.time + delay_to_tick(stop)),
                forced: p.spu.forced,
                bitmaps: vec![p.spu.bitmap(&self.palette)],
            })
            .collect();
        cues.sort_by_key(|c| c.start);
        close_open_ends(&mut cues);
        let language = (!s.language.is_empty()).then(|| s.language.clone());
        Some(BitmapTrack { width: self.width, height: self.height, cues, language, warnings: self.warnings.clone() })
    }
}

/// Reads a VobSub pair: each `.idx` entry's unit is the first unit of its stream at its `filepos`
/// in the `.sub` file, or after it but before the smallest larger `filepos` of a later entry, that no
/// earlier entry took; decoded. A unit that is missing or does not decode is skipped with a
/// warning; reading stops, also with a warning, before the pictures would hold more than
/// [`MAX_TRACK_PIXELS`] pixels.
pub fn read_pair(idx: &[u8], sub: &[u8]) -> Result<VobSub> {
    let index = parse_idx(idx)?;
    let (units, scan_warnings) = scan_sub(sub)?;
    let mut warnings = index.warnings;
    for w in scan_warnings {
        warn(&mut warnings, || w);
    }
    // The units no entry has taken yet, by stream, position and scan order.
    let mut free: BTreeSet<(u8, u64, usize)> = units.iter().enumerate().map(|(i, u)| (u.stream, u.position, i)).collect();
    let mut pixels = 0usize;
    let mut full = false;
    let mut streams = Vec::with_capacity(index.streams.len());
    for s in index.streams {
        let mut pictures = Vec::with_capacity(s.entries.len());
        let bounds = search_bounds(&s.entries);
        for (entry, &bound) in s.entries.iter().zip(&bounds) {
            if full {
                break;
            }
            let Some(key) = free.range((s.index, entry.filepos, 0)..(s.index, bound, 0)).next().copied() else {
                warn(&mut warnings, || format!("stream {}: no unit at byte {:#x} of the .sub file", s.index, entry.filepos));
                continue;
            };
            free.remove(&key);
            let Some(unit) = units.get(key.2) else { continue };
            match decode_spu(&unit.data) {
                Ok(spu) if pixels + spu.pixels.len() > MAX_TRACK_PIXELS => {
                    warn(&mut warnings, || format!("more than {MAX_TRACK_PIXELS} pixels: the remaining units were skipped"));
                    full = true;
                }
                Ok(spu) => {
                    pixels += spu.pixels.len();
                    pictures.push(SubPicture { time: entry.time, spu });
                }
                Err(e) => warn(&mut warnings, || format!("stream {}: the unit at byte {:#x} was skipped: {e}", s.index, unit.position)),
            }
        }
        streams.push(VobSubStream { language: s.language, index: s.index, pictures });
    }
    Ok(VobSub { width: index.width, height: index.height, palette: index.palette, streams, warnings })
}

/// For each entry, the smallest position of a later entry past its own (`u64::MAX` for none):
/// where the search for its unit stops, so it never reaches a unit a later entry points at, also
/// when the positions are out of order. One pass from the end over the later positions.
fn search_bounds(entries: &[IdxEntry]) -> Vec<u64> {
    let mut bounds = vec![u64::MAX; entries.len()];
    let mut later = BTreeSet::new();
    for (bound, entry) in bounds.iter_mut().zip(entries).rev() {
        *bound = later.range((Bound::Excluded(entry.filepos), Bound::Unbounded)).next().copied().unwrap_or(u64::MAX);
        later.insert(entry.filepos);
    }
    bounds
}

/// Writes a VobSub pair: every unit encoded ([`encode_spu`]) and written to the `.sub` program
/// stream in time order (streams interleaved), and the `.idx` that indexes them, its times to the
/// nearest millisecond. Returns the `.idx` text and the `.sub` bytes. Each stream needs a stream
/// number of its own, 0 to 31.
pub fn write_pair(vobsub: &VobSub) -> Result<(String, Vec<u8>)> {
    let mut encoded = Vec::new();
    let mut numbers = BTreeSet::new();
    for (s, stream) in vobsub.streams.iter().enumerate() {
        if stream.index >= 32 || !numbers.insert(stream.index) {
            return Err(Error::Invalid("subpicture stream number"));
        }
        for (p, picture) in stream.pictures.iter().enumerate() {
            encoded.push((picture.time, s, p, encode_spu(&picture.spu)?));
        }
    }
    encoded.sort_by_key(|&(time, s, p, _)| (time, s, p));
    let units: Vec<(u8, Tick, &[u8])> =
        encoded.iter().filter_map(|(time, s, _, data)| Some((vobsub.streams.get(*s)?.index, *time, data.as_slice()))).collect();
    let (sub, positions) = write_sub(&units)?;

    let mut streams: Vec<IdxStream> =
        vobsub.streams.iter().map(|s| IdxStream { language: s.language.clone(), index: s.index, entries: Vec::new() }).collect();
    for ((time, s, _, _), filepos) in encoded.iter().zip(positions) {
        if let Some(stream) = streams.get_mut(*s) {
            stream.entries.push(IdxEntry { time: *time, filepos });
        }
    }
    let idx = Idx { width: vobsub.width, height: vobsub.height, palette: vobsub.palette, streams, warnings: Vec::new() };
    Ok((idx.to_text(), sub))
}
