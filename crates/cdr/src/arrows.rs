//! The arrowheads that outline records name: the `arrw` chunks of versions 3 on and the `arrx`
//! chunks of later files (R96, R97, R105), and what the `rarw` entries of a `.cmx` file share with
//! them (R106).

use std::collections::HashMap;
use std::sync::Arc;

use crate::bitmap::Fault;
use crate::bytes::Rd;
use crate::geometry::path_of;
use crate::layout::Profile;
use crate::limits::Budget;
use crate::model::{Arrowhead, Geometry, Pt};
use crate::riff::Chunk;
use crate::tiles::path_box;

/// Head units in one outline width (R96, R106).
const UNITS: f64 = 127_000.0;
/// Head units in one outline width in the 16-bit records before version 6 (R105).
const SHORT_UNITS: f64 = 500.0;

/// The arrowheads of one read.
#[derive(Default)]
pub(crate) struct Heads<'b> {
    /// The ids of the start and end arrowheads of the outline records read, by outline id, for
    /// those that name any (R12).
    pub(crate) named: HashMap<u32, [u32; 2]>,
    /// The `arrw` and `arrx` chunks not yet looked at, in file order, and those looked at by id.
    /// They are looked at only as far as an arrowhead that a line names.
    pub(crate) list: std::vec::IntoIter<&'b Chunk>,
    pub(crate) chunks: HashMap<u32, HeadChunk<'b>>,
    /// The arrowheads decoded on first use; `None` for one that draws nothing, that can't be read
    /// or that the file does not hold.
    pub(crate) read: HashMap<u32, Option<Arc<Arrowhead>>>,
}

/// An arrowhead's chunk.
#[derive(Clone, Copy)]
pub(crate) struct HeadChunk<'b> {
    data: &'b [u8],
    /// Where the point count lies.
    count_at: usize,
    /// The stop and the points are i16 (R105).
    short: bool,
}

impl<'b> HeadChunk<'b> {
    /// The chunk `id` (`arrw` or `arrx`) that holds `data`, with the id outlines name it by.
    pub(crate) fn new(id: &[u8; 4], data: &'b [u8], p: &Profile) -> Option<(u32, HeadChunk<'b>)> {
        let count_at = match id {
            b"arrx" => 268,
            _ if p.short => 6,
            _ => 8,
        };
        Some((Rd::new(data).u32()? & p.head_ids, HeadChunk { data, count_at, short: p.short }))
    }

    /// The arrowhead, or `None` for one that draws nothing. Its points count toward the read's
    /// coordinates.
    pub(crate) fn read(&self, budget: &mut Budget) -> Result<Option<Arrowhead>, Fault> {
        let (points, types, stop) = self.fields().ok_or(Fault::Damaged)?;
        if !budget.take_coordinates(types.len()) {
            return Err(Fault::Limit);
        }
        let mut r = Rd::new(points);
        Ok(head(&mut r, types, stop, self.short))
    }

    /// The bytes of the points, their type bytes, and how far the line stops from its end: the
    /// record gives where the points start, from the point count on. `None` when the points or the
    /// type bytes don't fit the record or overlap.
    fn fields(&self) -> Option<(&'b [u8], &'b [u8], f64)> {
        let stop = number(&mut Rd::at(self.data, 4), self.short)?;
        let mut r = Rd::at(self.data, self.count_at);
        let (count, start) = (usize::from(r.u16()?), usize::from(r.u16()?));
        r.skip(2)?;
        let types = r.bytes(count)?;
        r.skip((self.count_at + start).checked_sub(r.pos())?)?;
        let size = if self.short { 4 } else { 8 };
        Some((r.bytes(size * count)?, types, stop))
    }
}

/// A signed number, an i16 when `short` and else an i32.
fn number(r: &mut Rd, short: bool) -> Option<f64> {
    if short { r.i16().map(f64::from) } else { r.i32().map(f64::from) }
}

/// The arrowhead of the points `r` holds, one for each of `types`, whose line stops `stop` units
/// from its end; `None` for one that draws nothing.
fn head(r: &mut Rd, types: &[u8], stop: f64, short: bool) -> Option<Arrowhead> {
    let units = if short { SHORT_UNITS } else { UNITS };
    let mut at = Vec::with_capacity(types.len());
    for _ in types {
        at.push(Pt { x: number(r, short)? / units, y: number(r, short)? / units });
    }
    let path = path_of(&at, types);
    // The line ends at its own end or under the head, whatever the record says.
    path_box(&path).map(|[left, ..]| Arrowhead { path, stop: (stop / units).clamp(0.0, (-left).max(0.0)) })
}

/// The arrowhead in field 1 of a `rarw` entry (R106): a u16 point count, the points (i32 x and y),
/// a type byte for each and, as a u32, how far from its end the line stops. `None` for one that
/// draws nothing. Its points count toward the read's coordinates.
pub(crate) fn cmx_head(data: &[u8], budget: &mut Budget) -> Result<Option<Arrowhead>, Fault> {
    let fields = || {
        let mut r = Rd::new(data);
        let count = usize::from(r.u16()?);
        Some((r.bytes(8 * count)?, r.bytes(count)?, r.u32()?))
    };
    let (points, types, stop) = fields().ok_or(Fault::Damaged)?;
    if !budget.take_coordinates(types.len()) {
        return Err(Fault::Limit);
    }
    Ok(head(&mut Rd::new(points), types, f64::from(stop), false))
}

/// Whether a shape has the ends of an open subpath, where arrowheads go.
pub(crate) fn has_ends(g: &Geometry) -> bool {
    matches!(g, Geometry::Path(p) if p.subpaths.iter().any(|s| !s.closed))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Limits;
    use crate::model::Segment;
    use crate::synth::{arrow, arrow_short};

    /// The three layouts of a record: 16-bit, `arrw` and `arrx`.
    const LAYOUTS: [Layout; 3] = [Layout::Short, Layout::Arrw, Layout::Arrx];

    #[derive(Clone, Copy, Debug)]
    enum Layout {
        Short,
        Arrw,
        Arrx,
    }

    impl Layout {
        /// A record of arrowhead 9.
        fn record(self, stop: f64, points: &[(f64, f64, u8)], gap: usize) -> Vec<u8> {
            match self {
                Layout::Short => arrow_short(9, stop, points, gap),
                Layout::Arrw => arrow(9, false, stop, points, gap),
                Layout::Arrx => arrow(9, true, stop, points, gap),
            }
        }

        fn chunk(self, b: &[u8]) -> Option<(u32, HeadChunk<'_>)> {
            let (id, version) = match self {
                Layout::Short => (b"arrw", 500),
                Layout::Arrw => (b"arrw", 1200),
                Layout::Arrx => (b"arrx", 1700),
            };
            HeadChunk::new(id, b, &crate::layout::for_version(version).unwrap())
        }
    }

    fn budget() -> Budget {
        Budget::new(Limits::default())
    }

    /// The point list starts where the record says: 1 byte after the type bytes in most sample
    /// files, 2 or none in others.
    #[test]
    fn the_points_start_where_the_record_says() {
        let points = [(-4.0, 2.0, 0x04), (0.0, 0.0, 0x44), (-4.0, -2.0, 0x44)];
        for layout in LAYOUTS {
            for gap in 0..3 {
                let b = layout.record(1.5, &points, gap);
                let (id, chunk) = layout.chunk(&b).unwrap();
                assert_eq!(id, 9);
                let head = chunk.read(&mut budget()).unwrap().unwrap();
                assert_eq!(head.stop, 1.5, "{layout:?} {gap}");
                let [v] = head.path.subpaths.as_slice() else { panic!("{:?}", head.path) };
                assert_eq!((v.start, v.closed), (Pt { x: -4.0, y: 2.0 }, false), "{layout:?} {gap}");
                assert_eq!(v.segments, [Segment::Line(Pt { x: 0.0, y: 0.0 }), Segment::Line(Pt { x: -4.0, y: -2.0 })]);
            }
        }
    }

    /// A record laid out by hand as versions 3 to 5 store one: 500 units are an outline width.
    #[test]
    fn a_16_bit_record_reads_field_by_field() {
        let mut b = vec![7, 0, 0x0a, 0, 0xee, 0x02, 3, 0, 10, 0, 0, 0, 0x04, 0x44, 0x44, 0];
        b.extend([-2000i16, 1000, 0, 0, -2000, -1000].iter().flat_map(|v| v.to_le_bytes()));
        for (version, named) in [(300, 0x000a_0007), (400, 7), (500, 0x000a_0007)] {
            let (id, chunk) = HeadChunk::new(b"arrw", &b, &crate::layout::for_version(version).unwrap()).unwrap();
            assert_eq!(id, named, "{version}");
            let head = chunk.read(&mut budget()).unwrap().unwrap();
            assert_eq!((head.stop, head.path.subpaths[0].start), (1.5, Pt { x: -4.0, y: 2.0 }), "{version}");
        }
    }

    #[test]
    fn a_cmx_arrowhead_reads_and_one_that_does_not_fit_its_field_is_damage() {
        let mut b = vec![3, 0];
        b.extend([-508_000i32, 254_000, 0, 0, -508_000, -254_000].iter().flat_map(|v| v.to_le_bytes()));
        b.extend([0x04, 0x44, 0x44]);
        b.extend(190_500u32.to_le_bytes());
        let head = cmx_head(&b, &mut budget()).unwrap().unwrap();
        assert_eq!((head.stop, head.path.subpaths[0].start), (1.5, Pt { x: -4.0, y: 2.0 }));
        assert_eq!(head.path.subpaths[0].segments.len(), 2);
        for len in 0..b.len() {
            assert_eq!(cmx_head(&b[..len], &mut budget()), Err(Fault::Damaged), "{len}");
        }
        let mut few = Budget::new(Limits { coordinates: 2, ..Limits::default() });
        assert_eq!(cmx_head(&b, &mut few), Err(Fault::Limit));
        // No points, and so nothing to draw.
        assert_eq!(cmx_head(&[0; 6], &mut budget()), Ok(None));
    }

    #[test]
    fn a_line_stops_between_its_end_and_the_back_of_the_head() {
        let points = [(-4.0, 2.0, 0x04), (1.0, 0.0, 0x44), (-4.0, -2.0, 0x44)];
        for (stored, stop) in [(-0.1, 0.0), (0.0, 0.0), (3.0, 3.0), (4.5, 4.0), (16_000.0, 4.0)] {
            let b = arrow(9, false, stored, &points, 1);
            let head = Layout::Arrw.chunk(&b).unwrap().1.read(&mut budget()).unwrap().unwrap();
            assert_eq!(head.stop, stop, "{stored}");
        }
    }

    /// Points that the head's path leaves out, and the control points of a curve, may lie behind
    /// the back of what it draws.
    #[test]
    fn the_back_of_the_head_is_where_its_path_reaches() {
        let triangle = [(-6.0, 3.0, 0x04), (0.0, 0.0, 0x44), (-6.0, -3.0, 0x44), (-6.0, 3.0, 0x4C)];
        // A move without a segment, and a control point that no curve ends.
        let alone = [&triangle[..], &[(-100.0, 0.0, 0x04)]].concat();
        let unended = [&triangle[..], &[(-100.0, 0.0, 0xC4)]].concat();
        // A curve that reaches three quarters of the way to its control points.
        let bow = vec![(0.0, 3.0, 0x04), (-8.0, 3.0, 0xC4), (-8.0, -3.0, 0xC4), (0.0, -3.0, 0x84)];
        for (points, back) in [(alone, 6.0), (unended, 6.0), (bow, 6.0)] {
            for (stored, stop) in [(5.0, 5.0), (7.0, back), (50.0, back)] {
                let b = arrow(9, false, stored, &points, 1);
                let head = Layout::Arrw.chunk(&b).unwrap().1.read(&mut budget()).unwrap().unwrap();
                assert_eq!((head.stop, head.path.subpaths.len()), (stop, 1), "{stored} {points:?}");
            }
        }
    }

    #[test]
    fn a_head_that_does_not_fit_its_record_is_damage_and_one_without_segments_is_no_head() {
        let points = [(-4.0, 2.0, 0x0C), (0.0, 0.0, 0x44), (-4.0, 2.0, 0x48)];
        for layout in LAYOUTS {
            let whole = layout.record(0.0, &points, 1);
            for len in 0..whole.len() {
                // A record too short for its id is no chunk.
                let Some((_, chunk)) = layout.chunk(&whole[..len]) else {
                    assert!(len < 4);
                    continue;
                };
                assert_eq!(chunk.read(&mut budget()), Err(Fault::Damaged), "{layout:?} {len}");
            }
            // Points that start inside the type bytes.
            let start_at = match layout {
                Layout::Short => 8,
                Layout::Arrw => 10,
                Layout::Arrx => 270,
            };
            let mut overlap = whole.clone();
            overlap[start_at] = 8;
            assert_eq!(layout.chunk(&overlap).unwrap().1.read(&mut budget()), Err(Fault::Damaged), "{layout:?}");
            let none = layout.record(0.0, &points[..1], 1);
            assert_eq!(layout.chunk(&none).unwrap().1.read(&mut budget()), Ok(None), "{layout:?}");
        }
    }

    #[test]
    fn a_head_counts_its_points_toward_the_coordinate_limit() {
        for layout in LAYOUTS {
            let b = layout.record(0.0, &[(-4.0, 2.0, 0x04), (0.0, 0.0, 0x44), (-4.0, -2.0, 0x44)], 1);
            let (_, chunk) = layout.chunk(&b).unwrap();
            for (coordinates, fits) in [(2, false), (3, true)] {
                let read = chunk.read(&mut Budget::new(Limits { coordinates, ..Limits::default() }));
                assert_eq!(read.is_ok(), fits, "{layout:?} {coordinates}");
                assert!(fits || read == Err(Fault::Limit));
            }
        }
    }
}
