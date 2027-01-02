//! The link table, `lnkt`, which names the objects that blends run between and along (R113) and
//! the path of each text set along one (R115), and the objects of drop shadows (R116) and
//! extrusions (R120). It also identifies paragraph text whose frame follows a shape.

use std::collections::{HashMap, HashSet};

use crate::Error;
use crate::bytes::u32_at;
use crate::limits::Budget;

/// The kinds of link read: a blend, a blend along a path, a text along a path, a shadow and an
/// extrusion.
const BLEND: u32 = 0x10;
const BLEND_ALONG: u32 = 0x20;
const TEXT_ALONG: u32 = 0x40;
/// A paragraph text frame and the shape its text flows within.
const TEXT_IN_SHAPE: u32 = 0xd0;
/// A drop shadow and the object that casts it.
const SHADOW: u32 = 0xe0;
/// An extrusion's linked group and the object it extrudes.
const EXTRUSION: u32 = 0x30;
/// The bytes before the earliest place of the table of offsets: a length, the link count and that
/// place.
const HEADER: usize = 12;

/// What the link table says of one blend.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct BlendLink {
    /// The numbers of the two objects it runs between.
    pub(crate) ends: [u32; 2],
    /// Whether its steps follow a path.
    pub(crate) along: bool,
    /// The number of the object with that path; `None` when the entry ends before it.
    pub(crate) path: Option<u32>,
}

/// The links of a table. Of several for one object, the first counts.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Links {
    /// By the number of the blend's linked group.
    pub(crate) blends: HashMap<u32, BlendLink>,
    /// The number of the path of each text set along one, by the number of the text.
    pub(crate) text_paths: HashMap<u32, u32>,
    /// The numbers of paragraph text frames whose shape the reader cannot preserve.
    pub(crate) shaped_text_frames: HashSet<u32>,
    /// The number of the object that casts each drop shadow, by the number of the shadow's linked
    /// group; `None` when the entry ends before it.
    pub(crate) shadows: HashMap<u32, Option<u32>>,
    /// The number of the object that each extrusion extrudes, by the number of the extrusion's
    /// linked group; `None` when the entry ends before it.
    pub(crate) extrusions: HashMap<u32, Option<u32>>,
    /// An extrusion link ended before its group, so an extrusion the table does not name cannot
    /// fall back to the object before it. A shorter entry that ends before its object keeps its
    /// group, without an object, and leaves this false.
    pub(crate) extrusions_damaged: bool,
    /// Whether the header, the offsets, the objects of every blend and the number of every shadow
    /// were there.
    pub(crate) whole: bool,
}

impl Links {
    /// Whether the table says which objects extrusions extrude: it is whole and no extrusion link
    /// ended before its group.
    pub(crate) fn extrusions_whole(&self) -> bool {
        self.whole && !self.extrusions_damaged
    }
}

/// The links of a `lnkt` chunk: a length, the link count, where the table of offsets starts, then
/// that table and the links. Links of other kinds are passed over, and so are those that don't lie
/// in the chunk. Each offset of a link counts toward the chunk limit.
pub(crate) fn read(b: &[u8], budget: &mut Budget) -> Result<Links, Error> {
    let mut out = Links::default();
    let (Some(count), Some(table)) = (u32_at(b, 4), u32_at(b, 8)) else { return Ok(out) };
    let (count, table) = (count as usize, table as usize);
    if count == 0 {
        out.whole = table <= b.len();
        return Ok(out);
    }
    if table < HEADER {
        return Ok(out);
    }
    let held = count.min(b.len().saturating_sub(table) / 4);
    if held == 0 {
        return Ok(out);
    }
    out.whole = held == count;
    // The table of offsets ends where the first of the links begins. The offset after those of the
    // links is where the last one ends.
    let mut links_from = b.len();
    let mut starts = Vec::new();
    let mut ends = Vec::new();
    for (i, at) in (table..).step_by(4).take(held + 1).enumerate() {
        let after = at + 4;
        if after > links_from {
            out.whole &= i == held;
            break;
        }
        let from = u32_at(b, at).map(|from| from as usize).filter(|from| (after..b.len()).contains(from));
        ends.extend(from);
        if i == held {
            break;
        }
        budget.take_chunks(1)?;
        out.whole &= from.is_some();
        links_from = from.map_or(links_from, |from| links_from.min(from));
        starts.extend(from);
    }
    // A link ends where the next one in the chunk starts, whatever the order of their offsets.
    ends.sort_unstable();
    for from in starts {
        let end = ends.get(ends.partition_point(|end| *end <= from)).copied().unwrap_or(b.len());
        let entry = b.get(from..end).unwrap_or_default();
        out.whole &= link(entry, &mut out).is_some();
    }
    Ok(out)
}

/// Adds the link that `entry` holds. `None` when it ends before its kind, the objects of a blend or the
/// number of a shadow, so that the table does not say what it links.
fn link(entry: &[u8], out: &mut Links) -> Option<()> {
    let word = |i: usize| u32_at(entry, 4 * i);
    match word(0)? {
        kind @ (BLEND | BLEND_ALONG) => {
            let (group, ends) = (word(1)?, [word(2)?, word(3)?]);
            let along = kind == BLEND_ALONG;
            out.blends.entry(group).or_insert(BlendLink { ends, along, path: word(4).filter(|_| along) });
        }
        TEXT_ALONG => {
            if let (Some(text), Some(path)) = (word(1), word(2)) {
                out.text_paths.entry(text).or_insert(path);
            }
        }
        TEXT_IN_SHAPE => {
            if let Some(frame) = word(1) {
                out.shaped_text_frames.insert(frame);
            }
        }
        SHADOW => {
            out.shadows.entry(word(1)?).or_insert(word(2));
        }
        EXTRUSION => {
            if let Some(group) = word(1) {
                out.extrusions.entry(group).or_insert(word(2));
            } else {
                out.extrusions_damaged = true;
            }
        }
        _ => {}
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Limits;
    use crate::synth::{Node, link_table};

    fn words(w: &[u32]) -> Vec<u8> {
        w.iter().flat_map(|v| v.to_le_bytes()).collect()
    }

    fn links(b: &[u8]) -> Links {
        read(b, &mut Budget::new(Limits::default())).unwrap()
    }

    fn blends(b: &[u8]) -> (HashMap<u32, BlendLink>, bool) {
        let links = links(b);
        (links.blends, links.whole)
    }

    fn text_paths(b: &[u8]) -> (HashMap<u32, u32>, bool) {
        let links = links(b);
        (links.text_paths, links.whole)
    }

    /// A group listed twice keeps its first link. A link past the chunk, one that ends before its
    /// objects and a table without its header or offsets leave the table read in part.
    #[test]
    fn blend_links_stop_within_their_bytes() {
        let first = BlendLink { ends: [2, 3], along: false, path: None };
        let twice = words(&[60, 3, 12, 24, 40, u32::MAX, 0x10, 1, 2, 3, 0x20, 1, 5, 6, 7]);
        assert_eq!(blends(&twice), (HashMap::from([(1, first)]), false));
        // The second link of another group, whole, without its path and without its last end.
        let two = words(&[60, 2, 12, 24, 40, 60, 0x10, 1, 2, 3, 0x20, 4, 5, 6, 7]);
        let along = |path| (4, BlendLink { ends: [5, 6], along: true, path });
        assert_eq!(blends(&two), (HashMap::from([(1, first), along(Some(7))]), true));
        assert_eq!(blends(&two[..56]), (HashMap::from([(1, first), along(None)]), true));
        assert_eq!(blends(&two[..52]), (HashMap::from([(1, first)]), false));
        // A link without its path takes none from the link after it.
        let short = words(&[56, 2, 12, 24, 40, 56, 0x20, 4, 5, 6, 0x10, 1, 2, 3]);
        assert_eq!(blends(&short), (HashMap::from([(1, first), along(None)]), true));
        // Nor when the offset between theirs is damaged.
        let gap = words(&[60, 3, 12, 28, 1, 44, 60, 0x20, 4, 5, 6, 0x10, 1, 2, 3]);
        assert_eq!(blends(&gap), (HashMap::from([(1, first), along(None)]), false));
        assert_eq!(blends(&words(&[12, 0, 12])), (HashMap::new(), true));
        for short in [words(&[]), words(&[12, 1]), words(&[12, 1, 400]), words(&[12, 0, 400]), words(&[12, u32::MAX, u32::MAX])] {
            assert_eq!(blends(&short), (HashMap::new(), false), "{short:?}");
        }
    }

    /// Links are read as far as the chunk holds them, whatever count it names, and the first path
    /// of a text is the one taken.
    #[test]
    fn a_damaged_link_table_gives_the_links_it_holds() {
        let Node::Chunk(_, whole) = link_table(&[[0x40, 1, 2], [0xd0, 5, 6], [0x40, 1, 3], [0x40, 7, 8]]) else { panic!("not a chunk") };
        assert_eq!(text_paths(&whole), (HashMap::from([(1, 2), (7, 8)]), true));
        let mut b = whole.clone();
        b[4..8].copy_from_slice(&u32::MAX.to_le_bytes());
        assert_eq!(text_paths(&b), (HashMap::from([(1, 2), (7, 8)]), false));
        // The last link's place lies past the chunk.
        b[24..28].copy_from_slice(&u32::MAX.to_le_bytes());
        assert_eq!(text_paths(&b), (HashMap::from([(1, 2)]), false));
        assert_eq!(text_paths(&whole[..10]), (HashMap::new(), false));
        // A text's link that ends before its path hides no blend.
        assert_eq!(text_paths(&words(&[28, 1, 12, 20, 28, 0x40, 1])), (HashMap::new(), true));
    }

    /// A shadow's link that ends before its object keeps the shadow's number, without an object.
    #[test]
    fn a_shadow_link_cut_short_names_no_object() {
        let b = words(&[44, 2, 12, 24, 36, 44, 0xe0, 7, 1, 0xe0, 8]);
        assert_eq!(links(&b).shadows, HashMap::from([(7, Some(1)), (8, None)]));
        assert!(links(&b).whole && !links(&words(&[24, 1, 12, 20, 24, 0xe0])).whole);
    }

    /// An extrusion's link names its linked group and the extruded object; one cut short keeps the
    /// group without an object. An entry cut before its group leaves the table whole for blends
    /// and shadows, but not for extrusions.
    #[test]
    fn an_extrusion_link_names_its_object() {
        let b = words(&[44, 2, 12, 24, 36, 44, 0x30, 7, 1, 0x30, 8]);
        assert_eq!(links(&b).extrusions, HashMap::from([(7, Some(1)), (8, None)]));
        assert!(links(&b).whole && links(&b).extrusions_whole());
        let short = links(&words(&[24, 1, 12, 20, 24, 0x30]));
        assert!(short.extrusions.is_empty() && short.whole && !short.extrusions_whole());
    }

    /// The words of a link are not taken for more offsets, even when they name a place in the chunk.
    #[test]
    fn the_table_of_offsets_ends_where_the_links_begin() {
        // The header names three links and holds one offset, and the link's second word is the
        // place of a link that no offset gives.
        let b = words(&[40, 3, 12, 16, 0x40, 28, 2, 0x40, 7, 8]);
        assert_eq!(text_paths(&b), (HashMap::from([(28, 2)]), false));
    }

    #[test]
    fn a_table_with_more_links_than_the_limit_is_refused() {
        let Node::Chunk(_, b) = link_table(&[[0x40, 1, 2], [0x40, 3, 4]]) else { panic!("not a chunk") };
        let within = |chunks| read(&b, &mut Budget::new(Limits { chunks, ..Limits::default() }));
        assert_eq!(within(2).map(|links| links.text_paths.len()).ok(), Some(2));
        assert!(matches!(within(1), Err(Error::Limit(_))));
        // A table that states more links than it has offsets for counts the offsets alone.
        let b = words(&[32, u32::MAX, 12, 16, 0x10, 7, 1, 2]);
        let within = |chunks| read(&b, &mut Budget::new(Limits { chunks, ..Limits::default() }));
        assert_eq!(within(1).map(|links| (links.blends.len(), links.whole)).ok(), Some((1, false)));
        assert!(matches!(within(0), Err(Error::Limit(_))));
    }
}
