//! Segments of a presentation graphics stream: building and parsing them.
//!
//! Each segment is a type byte, a 16-bit big-endian body length and the body.

use super::{Error, Result};

pub(crate) const PDS_TYPE: u8 = 0x14;
pub(crate) const ODS_TYPE: u8 = 0x15;
pub(crate) const PCS_TYPE: u8 = 0x16;
pub(crate) const WDS_TYPE: u8 = 0x17;
pub(crate) const END_TYPE: u8 = 0x80;

/// The longest segment body [`ods`] makes. In a transport stream each segment goes in a PES
/// packet of its own with a PTS and a DTS, so its body is at most 65 535 (PES_packet_length)
/// − 3 (PES header flags and length) − 10 (PTS and DTS) − 3 (segment header) bytes.
pub const MAX_SEGMENT_BODY: usize = 65_519;

/// The first fragment of an object's data (the sequence descriptor).
const FIRST_IN_SEQUENCE: u8 = 0x80;
/// The last fragment of an object's data.
const LAST_IN_SEQUENCE: u8 = 0x40;
/// A composition object shows a cropped part of its object.
const OBJECT_CROPPED: u8 = 0x80;
/// A composition object shows even when subtitles are off.
const FORCED_ON: u8 = 0x40;
/// The frame rate byte written in compositions.
const FRAME_RATE: u8 = 0x10;

/// A palette entry: Y, Cr, Cb and alpha (transparency, 0 transparent to 255 opaque).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct PaletteEntry {
    pub id: u8,
    pub y: u8,
    pub cr: u8,
    pub cb: u8,
    pub alpha: u8,
}

/// A window: the part of the graphics plane a composition draws in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Window {
    pub id: u8,
    pub x: u16,
    pub y: u16,
    pub width: u16,
    pub height: u16,
}

/// The part of an object a composition object shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Crop {
    pub x: u16,
    pub y: u16,
    pub width: u16,
    pub height: u16,
}

/// An object placed by a composition.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CompositionObject {
    pub object_id: u16,
    pub window_id: u8,
    pub x: u16,
    pub y: u16,
    /// Shown even when the viewer has turned subtitles off.
    pub forced: bool,
    /// Shows only this part of the object, at `x`, `y`.
    pub crop: Option<Crop>,
}

/// What a composition does to the display.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CompositionState {
    /// Changes the display of the current epoch.
    #[default]
    Normal,
    /// Repeats everything needed to show the current display (a point to start decoding at).
    AcquisitionPoint,
    /// Starts a new epoch: the objects, palettes and windows before it are gone.
    EpochStart,
}

/// A presentation composition: the video size, and the objects shown from its time on.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Composition {
    pub width: u16,
    pub height: u16,
    pub number: u16,
    pub state: CompositionState,
    /// Only the palette changed since the previous composition.
    pub palette_update: bool,
    pub palette_id: u8,
    /// No objects: the display is cleared.
    pub objects: Vec<CompositionObject>,
}

/// An object definition segment: the object's whole data, or one fragment of it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ObjectFragment {
    pub id: u16,
    pub version: u8,
    /// The first fragment: it carries the size.
    pub first: bool,
    /// The last fragment: the data is complete.
    pub last: bool,
    /// The first fragment's object width and height.
    pub size: Option<(u16, u16)>,
    /// Run-length data ([`rle_decode`](super::rle_decode)).
    pub data: Vec<u8>,
}

/// One parsed segment.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Segment {
    Palette {
        id: u8,
        version: u8,
        entries: Vec<PaletteEntry>,
    },
    Object(ObjectFragment),
    Composition(Composition),
    Windows(Vec<Window>),
    End,
    /// A segment of another type (interactive graphics, text subtitles), with its type byte.
    Other(u8),
}

fn build(segment_type: u8, body: Vec<u8>) -> Result<Vec<u8>> {
    let length = u16::try_from(body.len()).map_err(|_| Error::TooLarge("segment"))?;
    let mut out = Vec::with_capacity(3 + body.len());
    out.push(segment_type);
    out.extend_from_slice(&length.to_be_bytes());
    out.extend_from_slice(&body);
    Ok(out)
}

/// A palette definition segment.
pub fn pds(palette_id: u8, version: u8, entries: &[PaletteEntry]) -> Result<Vec<u8>> {
    let mut body = vec![palette_id, version];
    for e in entries {
        body.extend_from_slice(&[e.id, e.y, e.cr, e.cb, e.alpha]);
    }
    build(PDS_TYPE, body)
}

/// Object definition segments for one object: one segment when it fits
/// [`MAX_SEGMENT_BODY`], else a first fragment and continuations.
pub fn ods(object_id: u16, version: u8, width: u16, height: u16, rle: &[u8]) -> Result<Vec<Vec<u8>>> {
    // The data length counts the width and height before the run-length data.
    let data_len = u32::try_from(rle.len() + 4).ok().filter(|&n| n <= 0xFF_FFFF).ok_or(Error::TooLarge("object data"))?;
    let first_room = MAX_SEGMENT_BODY - 11;
    let (first, mut rest) = rle.split_at(rle.len().min(first_room));
    let flags = if rest.is_empty() { FIRST_IN_SEQUENCE | LAST_IN_SEQUENCE } else { FIRST_IN_SEQUENCE };
    let mut body = Vec::with_capacity(11 + first.len());
    body.extend_from_slice(&object_id.to_be_bytes());
    body.extend_from_slice(&[version, flags]);
    body.extend_from_slice(&data_len.to_be_bytes()[1..]);
    body.extend_from_slice(&width.to_be_bytes());
    body.extend_from_slice(&height.to_be_bytes());
    body.extend_from_slice(first);
    let mut segments = vec![build(ODS_TYPE, body)?];
    while !rest.is_empty() {
        let (part, next) = rest.split_at(rest.len().min(MAX_SEGMENT_BODY - 4));
        let mut body = Vec::with_capacity(4 + part.len());
        body.extend_from_slice(&object_id.to_be_bytes());
        body.extend_from_slice(&[version, if next.is_empty() { LAST_IN_SEQUENCE } else { 0 }]);
        body.extend_from_slice(part);
        segments.push(build(ODS_TYPE, body)?);
        rest = next;
    }
    Ok(segments)
}

/// An end of display set segment.
pub fn end() -> Vec<u8> {
    vec![END_TYPE, 0, 0]
}

/// A window definition segment.
pub fn wds(windows: &[Window]) -> Result<Vec<u8>> {
    let count = u8::try_from(windows.len()).map_err(|_| Error::TooLarge("window list"))?;
    let mut body = vec![count];
    for w in windows {
        body.push(w.id);
        for v in [w.x, w.y, w.width, w.height] {
            body.extend_from_slice(&v.to_be_bytes());
        }
    }
    build(WDS_TYPE, body)
}

/// A presentation composition segment.
pub fn pcs(c: &Composition) -> Result<Vec<u8>> {
    let count = u8::try_from(c.objects.len()).map_err(|_| Error::TooLarge("composition object list"))?;
    let mut body = Vec::new();
    body.extend_from_slice(&c.width.to_be_bytes());
    body.extend_from_slice(&c.height.to_be_bytes());
    body.push(FRAME_RATE);
    body.extend_from_slice(&c.number.to_be_bytes());
    body.push(match c.state {
        CompositionState::Normal => 0x00,
        CompositionState::AcquisitionPoint => 0x40,
        CompositionState::EpochStart => 0x80,
    });
    body.push(if c.palette_update { 0x80 } else { 0x00 });
    body.push(c.palette_id);
    body.push(count);
    for o in &c.objects {
        body.extend_from_slice(&o.object_id.to_be_bytes());
        body.push(o.window_id);
        body.push(if o.crop.is_some() { OBJECT_CROPPED } else { 0 } | if o.forced { FORCED_ON } else { 0 });
        body.extend_from_slice(&o.x.to_be_bytes());
        body.extend_from_slice(&o.y.to_be_bytes());
        if let Some(crop) = o.crop {
            for v in [crop.x, crop.y, crop.width, crop.height] {
                body.extend_from_slice(&v.to_be_bytes());
            }
        }
    }
    build(PCS_TYPE, body)
}

/// Reads big-endian fields from a segment body.
struct Fields<'a> {
    body: &'a [u8],
    pos: usize,
}

impl Fields<'_> {
    fn u8(&mut self) -> Result<u8> {
        let v = *self.body.get(self.pos).ok_or(Error::Truncated("segment"))?;
        self.pos += 1;
        Ok(v)
    }

    fn u16(&mut self) -> Result<u16> {
        Ok(u16::from_be_bytes([self.u8()?, self.u8()?]))
    }

    fn rest(&self) -> &[u8] {
        self.body.get(self.pos..).unwrap_or_default()
    }
}

/// Parses one segment: its type, length and body. Bytes after the body are ignored.
pub fn parse_segment(data: &[u8]) -> Result<Segment> {
    let &[kind, hi, lo] = data.get(..3).ok_or(Error::Truncated("segment header"))? else {
        return Err(Error::Truncated("segment header"));
    };
    let body = data.get(3..3 + usize::from(u16::from_be_bytes([hi, lo]))).ok_or(Error::Truncated("segment"))?;
    let mut f = Fields { body, pos: 0 };
    Ok(match kind {
        PDS_TYPE => {
            let (id, version) = (f.u8()?, f.u8()?);
            let entries = f.rest().as_chunks::<5>().0.iter().map(|&[id, y, cr, cb, alpha]| PaletteEntry { id, y, cr, cb, alpha }).collect();
            Segment::Palette { id, version, entries }
        }
        ODS_TYPE => {
            let id = f.u16()?;
            let (version, flags) = (f.u8()?, f.u8()?);
            let first = flags & FIRST_IN_SEQUENCE != 0;
            let size = if first {
                let _data_length = [f.u8()?, f.u8()?, f.u8()?];
                Some((f.u16()?, f.u16()?))
            } else {
                None
            };
            Segment::Object(ObjectFragment { id, version, first, last: flags & LAST_IN_SEQUENCE != 0, size, data: f.rest().to_vec() })
        }
        PCS_TYPE => {
            let (width, height) = (f.u16()?, f.u16()?);
            let _frame_rate = f.u8()?;
            let number = f.u16()?;
            let state = match f.u8()? & 0xC0 {
                0x00 => CompositionState::Normal,
                0x40 => CompositionState::AcquisitionPoint,
                _ => CompositionState::EpochStart,
            };
            let palette_update = f.u8()? & 0x80 != 0;
            let palette_id = f.u8()?;
            let count = f.u8()?;
            let mut objects = Vec::with_capacity(usize::from(count));
            for _ in 0..count {
                let object_id = f.u16()?;
                let window_id = f.u8()?;
                let flags = f.u8()?;
                let (x, y) = (f.u16()?, f.u16()?);
                let crop =
                    if flags & OBJECT_CROPPED != 0 { Some(Crop { x: f.u16()?, y: f.u16()?, width: f.u16()?, height: f.u16()? }) } else { None };
                objects.push(CompositionObject { object_id, window_id, x, y, forced: flags & FORCED_ON != 0, crop });
            }
            Segment::Composition(Composition { width, height, number, state, palette_update, palette_id, objects })
        }
        WDS_TYPE => {
            let count = f.u8()?;
            let mut windows = Vec::with_capacity(usize::from(count));
            for _ in 0..count {
                windows.push(Window { id: f.u8()?, x: f.u16()?, y: f.u16()?, width: f.u16()?, height: f.u16()? });
            }
            Segment::Windows(windows)
        }
        END_TYPE => Segment::End,
        other => Segment::Other(other),
    })
}
