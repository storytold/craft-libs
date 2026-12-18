//! OfficeArt as Publisher writes it in a `.pub` file's `Escher/EscherStm` stream (observed in files
//! saved by Publisher 2007 and 2016).
//! Two things in its layout need a Publisher reader:
//!
//! - Between the top-level containers sits a `u32` that no record length counts, a departure from
//!   [MS-ODRAW]: after the `OfficeArtDggContainer` and after every `OfficeArtDgContainer` but the
//!   last, which ends the stream. It holds the drawing index of the container that follows, and
//!   Publisher refuses a file where it is wrong or missing. [`Drawings`] walks the top level past it.
//! - [MS-ODRAW] leaves the bodies of the client records to the host. Publisher's
//!   `OfficeArtClientAnchor`, `OfficeArtClientData` and `OfficeArtClientTextbox` bodies are a
//!   `u32` equal to the record's length, then (`u16` id, `u32` value) pairs: see [`pairs`].
//!
//! The record framing is otherwise the standard one: the records inside a container, and the delay
//! stream's BLIPs, are read with [`Records`](crate::record::Records) as for the other formats.
//! Written from the clean-room record in `clean-room/publisher/` (`SPEC.md`, `SPEC-2.md`) alone. That
//! record observed files saved by Publisher 2007 and 2016 and checked the pub-format notes'
//! prose (<https://alehel.github.io/pub-format/>, chapter 4) and [MS-ODRAW] against them.

use crate::record::{Rec, u32_at};
use crate::rt;

/// Pair ids in Publisher's client records.
pub mod id {
    /// `OfficeArtClientAnchor`: the shape's left edge, a signed EMU offset from the page centre.
    pub const LEFT: u16 = 0x2001;
    /// `OfficeArtClientAnchor`: the top edge, from the page centre, y down.
    pub const TOP: u16 = 0x2002;
    /// `OfficeArtClientAnchor`: the right edge.
    pub const RIGHT: u16 = 0x2003;
    /// `OfficeArtClientAnchor`: the bottom edge.
    pub const BOTTOM: u16 = 0x2004;
    /// `OfficeArtClientData`: the shape's number in the `Contents` stream, where the page that
    /// lists it says which page the shape is on.
    pub const SHAPE: u16 = 0x6801;
    /// `OfficeArtClientTextbox`: the text story the box shows (linked boxes share it), the story
    /// id `Contents` gives the shape.
    pub const STORY: u16 = 0x2001;
}

/// The top-level records of a Publisher `EscherStm`: the drawing group, then each drawing, with
/// the drawing index between them skipped. It is skipped wherever bytes remain after one of those
/// containers, which is where Publisher writes it, so the last drawing needs none after it.
#[derive(Clone, Debug)]
pub struct Drawings<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Drawings<'a> {
    pub fn new(stream: &'a [u8]) -> Self {
        Drawings { bytes: stream, at: 0 }
    }
}

impl<'a> Iterator for Drawings<'a> {
    type Item = Rec<'a>;
    fn next(&mut self) -> Option<Rec<'a>> {
        let r = Rec::at(self.bytes, self.at)?;
        self.at = self.at.checked_add(r.span())?;
        if matches!(r.kind, rt::DGG_CONTAINER | rt::DG_CONTAINER) && self.at < self.bytes.len() {
            self.at = self.at.checked_add(4)?;
        }
        Some(r)
    }
}

/// The pairs of a Publisher client record body, if it starts with the record's length and is all
/// there. A body that doesn't start with it is not this layout, and one cut short can't be
/// trusted: both give `None`. A tail too short for a whole pair is ignored.
pub fn pairs<'a>(rec: &Rec<'a>) -> Option<Pairs<'a>> {
    let whole = usize::try_from(rec.len).ok()? == rec.data.len();
    (whole && u32_at(rec.data, 0)? == rec.len).then(|| Pairs { body: rec.data.get(4..).unwrap_or_default() })
}

/// A client record's (id, value) pairs, in file order.
#[derive(Clone, Copy, Debug)]
pub struct Pairs<'a> {
    body: &'a [u8],
}

impl<'a> Pairs<'a> {
    pub fn iter(&self) -> impl Iterator<Item = (u16, u32)> + 'a {
        self.body.as_chunks::<6>().0.iter().map(|&[a, b, c, d, e, f]| (u16::from_le_bytes([a, b]), u32::from_le_bytes([c, d, e, f])))
    }

    /// The first value with this id. Records with only some of the ids occur, so look values up
    /// by id, never by position.
    pub fn get(&self, id: u16) -> Option<u32> {
        self.iter().find(|&(i, _)| i == id).map(|(_, v)| v)
    }
}

/// A client anchor's box, `[left, top, right, bottom]` in EMUs from the page centre, y down, each
/// pair put in order. `None` unless `rec` is an `OfficeArtClientAnchor` with all four edges.
///
/// As elsewhere in [MS-ODRAW], a shape turned by 45°–135° or 225°–315° is stored with its box
/// turned a quarter about its centre (width and height swapped), so its frame is that box turned
/// back. Compute widths and heights in `i64`: an edge pair can span more than `i32` holds.
pub fn anchor(rec: &Rec) -> Option<[i32; 4]> {
    if rec.kind != rt::CLIENT_ANCHOR {
        return None;
    }
    let p = pairs(rec)?;
    let at = |id| p.get(id).map(|v| v as i32);
    let (l, t, r, b) = (at(id::LEFT)?, at(id::TOP)?, at(id::RIGHT)?, at(id::BOTTOM)?);
    Some([l.min(r), t.min(b), l.max(r), t.max(b)])
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;
    use crate::record::Records;
    use crate::record::build::{atom, container};

    fn client(kind: u16, pairs: &[(u16, u32)]) -> Vec<u8> {
        let mut body = Vec::new();
        for &(id, v) in pairs {
            body.extend_from_slice(&id.to_le_bytes());
            body.extend_from_slice(&v.to_le_bytes());
        }
        let len = (body.len() + 4) as u32;
        atom(kind, 0, &[len.to_le_bytes().to_vec(), body].concat())
    }

    /// A drawing with id `dgid`: its `OfficeArtFDG` and one shape anchored on the page.
    fn drawing(dgid: u16) -> Vec<u8> {
        let anchor = client(rt::CLIENT_ANCHOR, &[(id::LEFT, 1), (id::TOP, 2), (id::RIGHT, 3), (id::BOTTOM, 4)]);
        let sp = container(rt::SP_CONTAINER, 0, &[atom(rt::FSP, 1, &[0; 8]), anchor]);
        container(rt::DG_CONTAINER, 0, &[atom(0xF008, dgid, &[0; 8]), container(rt::SPGR_CONTAINER, 0, &[sp])])
    }

    /// Publisher's layout: the drawing group, then each drawing after its index, none after the last.
    fn stream() -> Vec<u8> {
        let dgg = container(rt::DGG_CONTAINER, 0, &[atom(0xF006, 0, &[0; 16])]);
        [dgg, 2u32.to_le_bytes().to_vec(), drawing(3), 1u32.to_le_bytes().to_vec(), drawing(2), 0u32.to_le_bytes().to_vec(), drawing(1)].concat()
    }

    #[test]
    fn the_walk_finds_every_drawing_past_the_indexes() {
        let s = stream();
        let kinds: Vec<_> = Drawings::new(&s).map(|r| r.kind).collect();
        assert_eq!(kinds, [rt::DGG_CONTAINER, rt::DG_CONTAINER, rt::DG_CONTAINER, rt::DG_CONTAINER]);
        // Each drawing's own records are intact.
        let ids: Vec<_> = Drawings::new(&s).filter_map(|r| r.child(0xF008)).map(|f| f.instance).collect();
        assert_eq!(ids, [3, 2, 1]);
        // The plain walk reads the index as the start of a header, and finds no drawing at all.
        assert!(Records::new(&s).all(|r| r.kind != rt::DG_CONTAINER));
    }

    #[test]
    fn a_stream_cut_inside_an_index_or_the_next_header_ends_the_walk() {
        let s = stream();
        let dgg_end = Rec::at(&s, 0).unwrap().span();
        for cut in [dgg_end + 2, dgg_end + 6] {
            let kinds: Vec<_> = Drawings::new(&s[..cut]).map(|r| r.kind).collect();
            assert_eq!(kinds, [rt::DGG_CONTAINER]);
        }
    }

    #[test]
    fn client_pairs_are_read_by_id() {
        let r = client(rt::CLIENT_DATA, &[(0x2002, 7), (id::SHAPE, 296)]);
        let p = pairs(&Rec::at(&r, 0).unwrap()).unwrap();
        assert_eq!(p.get(id::SHAPE), Some(296));
        assert_eq!(p.get(0x2002), Some(7));
        assert_eq!(p.get(0x2003), None);
        // Zero pairs: just the length.
        let empty = client(rt::CLIENT_ANCHOR, &[]);
        assert_eq!(pairs(&Rec::at(&empty, 0).unwrap()).unwrap().iter().count(), 0);
    }

    #[test]
    fn a_body_that_does_not_start_with_its_length_is_not_pairs() {
        let mut r = client(rt::CLIENT_DATA, &[(id::SHAPE, 1)]);
        r[8] ^= 1;
        assert!(pairs(&Rec::at(&r, 0).unwrap()).is_none());
        // Cut short, the length no longer matches the bytes there.
        let r = client(rt::CLIENT_DATA, &[(id::SHAPE, 1), (0x2002, 2)]);
        assert!(pairs(&Rec::at(&r[..r.len() - 3], 0).unwrap()).is_none());
        // Cut short where the leading length happens to equal the bytes left: the header's
        // length still says the record is longer.
        let mut r = client(rt::CLIENT_ANCHOR, &[(id::LEFT, 5)]);
        r[4..8].copy_from_slice(&22u32.to_le_bytes());
        assert!(pairs(&Rec::at(&r, 0).unwrap()).is_none());
        // Too short for the length itself.
        assert!(pairs(&Rec::at(&atom(rt::CLIENT_DATA, 0, &[4, 0]), 0).unwrap()).is_none());
    }

    #[test]
    fn a_tail_shorter_than_a_pair_is_ignored() {
        let body = [13u32.to_le_bytes().as_slice(), &id::SHAPE.to_le_bytes(), &5u32.to_le_bytes(), &[0xAA, 0xBB, 0xCC]].concat();
        let r = atom(rt::CLIENT_DATA, 0, &body);
        let p = pairs(&Rec::at(&r, 0).unwrap()).unwrap();
        assert_eq!(p.iter().collect::<Vec<_>>(), [(id::SHAPE, 5)]);
    }

    #[test]
    fn an_anchor_needs_all_four_edges_and_comes_out_in_order() {
        let r = client(rt::CLIENT_ANCHOR, &[(id::LEFT, 10), (id::TOP, (-5i32) as u32), (id::RIGHT, 2), (id::BOTTOM, 8)]);
        let [l, t, r_, b] = anchor(&Rec::at(&r, 0).unwrap()).unwrap();
        assert!(l <= r_ && t <= b);
        assert!(t < 0);
        let partial = client(rt::CLIENT_ANCHOR, &[(id::LEFT, 1)]);
        assert!(anchor(&Rec::at(&partial, 0).unwrap()).is_none());
    }

    /// Pair ids mean different things in each client record type (0x2001 is an anchor's left
    /// edge but a text box's story), so only a client anchor has a box.
    #[test]
    fn only_a_client_anchor_has_a_box() {
        let edges = [(id::LEFT, 1), (id::TOP, 2), (id::RIGHT, 3), (id::BOTTOM, 4)];
        assert!(anchor(&Rec::at(&client(rt::CLIENT_ANCHOR, &edges), 0).unwrap()).is_some());
        for kind in [rt::CLIENT_DATA, rt::CLIENT_TEXTBOX] {
            assert!(anchor(&Rec::at(&client(kind, &edges), 0).unwrap()).is_none());
        }
    }
}
