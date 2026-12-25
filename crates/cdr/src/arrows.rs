//! The arrowheads that outline records name: the `arrw` chunks of versions 6 on and the `arrx`
//! chunks of later files (R96, R97).

use std::collections::HashMap;
use std::sync::Arc;

use crate::bitmap::Fault;
use crate::bytes::Rd;
use crate::geometry::path_of;
use crate::limits::Budget;
use crate::model::{Arrowhead, Pt};
use crate::riff::Chunk;
use crate::tiles::path_box;

/// Head units in one outline width (R96).
const UNITS: f64 = 127_000.0;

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
}

impl<'b> HeadChunk<'b> {
    /// The chunk `id` (`arrw` or `arrx`) that holds `data`, with the id outlines name it by.
    pub(crate) fn new(id: &[u8; 4], data: &'b [u8]) -> Option<(u32, HeadChunk<'b>)> {
        let count_at = if id == b"arrx" { 268 } else { 8 };
        Some((Rd::new(data).u32()?, HeadChunk { data, count_at }))
    }

    /// The arrowhead, or `None` for one that draws nothing. Its points count toward the read's
    /// coordinates.
    pub(crate) fn read(&self, budget: &mut Budget) -> Result<Option<Arrowhead>, Fault> {
        let (points, types, stop) = self.fields().ok_or(Fault::Damaged)?;
        if !budget.take_coordinates(types.len()) {
            return Err(Fault::Limit);
        }
        let mut r = Rd::new(points);
        let mut at = Vec::with_capacity(types.len());
        while let (Some(x), Some(y)) = (r.i32(), r.i32()) {
            at.push(Pt { x: f64::from(x) / UNITS, y: f64::from(y) / UNITS });
        }
        let path = path_of(&at, types);
        // The line ends at its own end or under the head, whatever the record says.
        Ok(path_box(&path).map(|[left, ..]| Arrowhead { path, stop: (f64::from(stop) / UNITS).clamp(0.0, (-left).max(0.0)) }))
    }

    /// The bytes of the points, their type bytes, and how far the line stops from its end: the
    /// record gives where the points start, from the point count on. `None` when the points or the
    /// type bytes don't fit the record or overlap.
    fn fields(&self) -> Option<(&'b [u8], &'b [u8], i32)> {
        let stop = Rd::at(self.data, 4).i32()?;
        let mut r = Rd::at(self.data, self.count_at);
        let (count, start) = (usize::from(r.u16()?), usize::from(r.u16()?));
        r.skip(2)?;
        let types = r.bytes(count)?;
        r.skip((self.count_at + start).checked_sub(r.pos())?)?;
        Some((r.bytes(8 * count)?, types, stop))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Limits;
    use crate::model::Segment;
    use crate::synth::arrow;

    fn budget() -> Budget {
        Budget::new(Limits::default())
    }

    /// The point list starts where the record says: 1 byte after the type bytes in most sample
    /// files, 2 or none in others.
    #[test]
    fn the_points_start_where_the_record_says() {
        let points = [(-4.0, 2.0, 0x04), (0.0, 0.0, 0x44), (-4.0, -2.0, 0x44)];
        for later in [false, true] {
            for gap in 0..3 {
                let b = arrow(9, later, 1.5, &points, gap);
                let (id, chunk) = HeadChunk::new(if later { b"arrx" } else { b"arrw" }, &b).unwrap();
                assert_eq!(id, 9);
                let head = chunk.read(&mut budget()).unwrap().unwrap();
                assert_eq!(head.stop, 1.5, "{later} {gap}");
                let [v] = head.path.subpaths.as_slice() else { panic!("{:?}", head.path) };
                assert_eq!((v.start, v.closed), (Pt { x: -4.0, y: 2.0 }, false), "{later} {gap}");
                assert_eq!(v.segments, [Segment::Line(Pt { x: 0.0, y: 0.0 }), Segment::Line(Pt { x: -4.0, y: -2.0 })]);
            }
        }
    }

    #[test]
    fn a_line_stops_between_its_end_and_the_back_of_the_head() {
        let points = [(-4.0, 2.0, 0x04), (1.0, 0.0, 0x44), (-4.0, -2.0, 0x44)];
        for (stored, stop) in [(-0.1, 0.0), (0.0, 0.0), (3.0, 3.0), (4.5, 4.0), (16_000.0, 4.0)] {
            let b = arrow(9, false, stored, &points, 1);
            let head = HeadChunk::new(b"arrw", &b).unwrap().1.read(&mut budget()).unwrap().unwrap();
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
                let head = HeadChunk::new(b"arrw", &b).unwrap().1.read(&mut budget()).unwrap().unwrap();
                assert_eq!((head.stop, head.path.subpaths.len()), (stop, 1), "{stored} {points:?}");
            }
        }
    }

    #[test]
    fn a_head_that_does_not_fit_its_record_is_damage_and_one_without_segments_is_no_head() {
        let points = [(-4.0, 2.0, 0x0C), (0.0, 0.0, 0x44), (-4.0, 2.0, 0x48)];
        for later in [false, true] {
            let id = if later { b"arrx" } else { b"arrw" };
            let whole = arrow(9, later, 0.0, &points, 1);
            for len in 0..whole.len() {
                // A record too short for its id is no chunk.
                let Some((_, chunk)) = HeadChunk::new(id, &whole[..len]) else {
                    assert!(len < 4);
                    continue;
                };
                assert_eq!(chunk.read(&mut budget()), Err(Fault::Damaged), "{len}");
            }
            // Points that start inside the type bytes.
            let mut overlap = whole.clone();
            overlap[if later { 270 } else { 10 }] = 8;
            assert_eq!(HeadChunk::new(id, &overlap).unwrap().1.read(&mut budget()), Err(Fault::Damaged));
            let none = arrow(9, later, 0.0, &points[..1], 1);
            assert_eq!(HeadChunk::new(id, &none).unwrap().1.read(&mut budget()), Ok(None));
        }
    }

    #[test]
    fn a_head_counts_its_points_toward_the_coordinate_limit() {
        let b = arrow(9, false, 0.0, &[(-4.0, 2.0, 0x04), (0.0, 0.0, 0x44), (-4.0, -2.0, 0x44)], 1);
        let (_, chunk) = HeadChunk::new(b"arrw", &b).unwrap();
        for (coordinates, fits) in [(2, false), (3, true)] {
            let read = chunk.read(&mut Budget::new(Limits { coordinates, ..Limits::default() }));
            assert_eq!(read.is_ok(), fits, "{coordinates}");
            assert!(fits || read == Err(Fault::Limit));
        }
    }
}
