//! The drawing the chunk index holds: pages, layers, objects and the fills, outlines and bitmaps
//! they name (R19 to R23, R79). Records are decoded only when an object refers to them.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;

use crate::arrows::{HeadChunk, Heads, has_ends};
use crate::bitmap::{self, Fault};
use crate::bytes::Rd;
use crate::fountain;
use crate::geometry;
use crate::inline;
use crate::layout::{self, Profile};
use crate::limits::Budget;
use crate::linked::{Bounds, Linked, settle_paths, unstretch};
use crate::links::Links;
use crate::model::{
    Align, Arrowhead, Arrowheads, Blend, BlendChain, BlendLayer, BlendPath, BlendSteps, Blended, Color, Drawing, DropShadow, Extrusion, Flags,
    FountainKind, Geometry, Guideline, Image, Layer, LayerKind, LeftOut, Matrix, Mono, Object, OpacityMask, OpacityPicture, Outline, Page, Paragraph,
    Path, Pixels, Pt, Raster, Run, Segment, Shape, Text, TextPath, Tiles, VectorTiles,
};
use crate::package::Reads;
use crate::records::{self, Fill, Loda, TileFill, TileSize, TileSource, VectorFill};
use crate::riff::{Chunk, Index, push};
use crate::script::{self, Script};
use crate::styles::{ScriptFonts, Styles};
use crate::{Error, Warning};
use crate::{blends, cmx, crop, extrusions, links, prefs, shadows, text, text16, tiles};

/// Object types (R6).
const RECTANGLE: u32 = 1;
const ELLIPSE: u32 = 2;
const CURVE: u32 = 3;
const BITMAP: u32 = 5;
const POLYGON: u32 = 0x14;
const GUIDELINE: u32 = 0x16;
const PATH: u32 = 0x25;
/// Most earlier distinct looks that a paragraph's newly resolved character style is compared with.
const MAX_LOOKS_COMPARED: usize = 256;
/// Most paragraphs, characters and character styles of parsed text kept for objects that name
/// the same `txsm` chunk again.
const MAX_TEXT_KEPT: usize = 1 << 16;

/// Argument types (R6, R20, R21, R33, R52).
const ARG_OUTLINE: u32 = 10;
const ARG_FILL: u32 = 20;
const ARG_COORDS: u32 = 30;
const ARG_TRANSFORMS: u32 = 100;
const ARG_STYLE: u32 = 200;
/// From version 6 the same number as a version 3 object's transforms: an object's running number
/// in the drawing (R113).
const ARG_NUMBER: u32 = 100;
/// The style string (R113).
const ARG_STYLE_TEXT: u32 = 201;
const ARG_NAME: u32 = 1000;
/// The settings of an effect, here of a blend (R113).
const ARG_EFFECT: u32 = 3000;
const ARG_LENS: u32 = 8000;
const ARG_CONTAINER: u32 = 8005;
const ARG_POLYGON: u32 = 11000;
const ARG_GRADIENT: u32 = 12010;
const ARG_WINDING: u32 = 14001;
const ARG_GUIDE: u32 = 16000;
const ARG_PAGE_SIZE: u32 = 19130;
/// Where a bitmap object's image id lies in its argument 30: after four coordinates and 32 bytes
/// (R79).
const BITMAP_ID_AT: usize = 48;
/// From version 9 (R100), the bitmap's outline point count follows its id and 20 bytes.
const BITMAP_PATH_AT: usize = BITMAP_ID_AT + 4 + 20;

/// The colors of a 1-bit bitmap that nothing colors (R79).
const BLACK_AND_WHITE: Mono = Mono { foreground: Some(Color::Gray(1.0)), background: Some(Color::Gray(0.0)) };

/// What a RIFF file that names a version before 3 is refused as.
const BEFORE_3: &str = "RIFF files of versions before 3";

/// A fill record, and what it is to a transparency once one has named it.
struct FillChunk<'b> {
    chunk: &'b Chunk,
    kind: Option<records::FillKind>,
}

/// What one read keeps while mapping.
struct Ctx<'a, 'b> {
    ix: &'b Index<'a>,
    p: Profile,
    budget: &'b mut Budget,
    warn: &'b mut Vec<Warning>,
    /// Fill and outline records by id, decoded on first use.
    fill_chunks: HashMap<u32, FillChunk<'b>>,
    outline_chunks: HashMap<u32, &'b Chunk>,
    fills: HashMap<u32, Fill>,
    outlines: HashMap<u32, Option<Rc<Outline>>>,
    heads: Heads<'b>,
    /// The `bmp ` chunks in file order, the next chunk to check, and the first chunk seen for
    /// each image ID (R78). The scan stops at the bitmap an object names.
    bitmap_list: Vec<&'b Chunk>,
    bitmap_next: usize,
    bitmap_chunks: HashMap<u32, &'b Chunk>,
    /// Bitmaps by image id, decoded on first use.
    bitmaps: HashMap<u32, Result<Arc<Raster>, Fault>>,
    /// What [`bitmap::mono_shown`] says of the 1-bit bitmaps of `bitmaps`, by raster, each looked
    /// through once however many objects show it.
    mono_shown: HashMap<*const Raster, (bool, bool)>,
    /// The `bmpf` chunks not yet looked at, in file order, those looked at by pattern id, and the
    /// pictures decoded (R90). As with `bmp ` chunks, none is looked at past the last one a fill
    /// names.
    pattern_list: std::vec::IntoIter<&'b Chunk>,
    pattern_chunks: HashMap<u32, &'b Chunk>,
    patterns: HashMap<u32, Result<Arc<Raster>, Fault>>,
    vectors: Vectors<'b>,
    links: LinkTable<'b>,
    /// The styles objects name in argument 200 (R45): `Err` when the file's style table doesn't
    /// parse.
    styles: Result<Styles, ()>,
    /// The groups of `LIST clpt` that containers clip, by the id in their `spnd` chunk (R46).
    clips: HashMap<u32, &'b Chunk>,
    /// Whether each group of `clips` that a bitmap names holds an object, in it or in a group
    /// inside it, or is past the depth limit, and whether it holds a guideline.
    clip_holds: HashMap<u32, (bool, bool)>,
    /// The clipped groups being read, innermost last.
    open_clips: Vec<u32>,
    /// Whether the walk of a clipped group stopped at the clipped chunk limit.
    clip_cut: bool,
    /// The chunks the object lists of clipped groups keep for themselves, by list, each found the
    /// first time a read needs it.
    own: HashMap<(*const Chunk, Own), Option<&'b Chunk>>,
    /// The matrices the `trfd` chunks of clipped groups' objects hold, by chunk; `None` for one
    /// that can't be read.
    trfds: HashMap<*const Chunk, Option<Matrix>>,
    /// The `txsm` chunks objects have named, by chunk: the text of one that parses, or why one was
    /// refused (no layout of R81 reads it, or it is past the text the read may still take, which
    /// only goes down).
    texts: HashMap<*const Chunk, Result<Rc<text::Txsm>, text::Refused>>,
    /// What the read left out, counted.
    left_out: LeftOut,
    /// Objects left out of the object lists, including linked effects that have no stored
    /// objects to measure. Guidelines do not count.
    dropped: usize,
    /// The shapes the read has mapped with points missing, and the matrices and boxes that place
    /// objects it could not read. Those of what a container clips are not counted.
    misplaced: usize,
    /// The paragraphs, characters and character styles of the text `texts` holds.
    texts_kept: usize,
    /// The frames and the paragraphs, characters and character styles, by chunk, of each `txsm`
    /// chunk that parsed and whose text is not kept: it is parsed again for each later object
    /// that names it.
    texts_unkept: HashMap<*const Chunk, (usize, usize)>,
    /// The `font` records not yet read, taken the first time a text object is read (R85).
    font_chunks: Vec<&'b Chunk>,
    /// Font family names by `font` record id and character set, and by id alone (R85).
    font_names: HashMap<(u16, u16), Arc<str>>,
    font_ids: HashMap<u16, Arc<str>>,
    /// Font family names of version 16 and later text, shared by the runs that use them (R110).
    json_fonts: HashMap<String, Arc<str>>,
    /// Whether two text outlines are equal, found once for each pair a read compares.
    outline_eq: OutlineEq,
    blends: BlendRead,
}

/// What a read gives beside the drawing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Extent {
    Drawing,
    Blends,
    /// Blends, live drop shadows (R116), transparency that a picture grades (R117) and live
    /// extrusions (R120).
    Effects,
}

struct BlendRead {
    enabled: bool,
    effects: bool,
    /// The paths that blends follow, by the number of their object.
    paths: HashMap<u32, Option<Arc<BlendPath>>>,
    numbers: HashMap<*const Chunk, Option<u32>>,
    /// The decoded settings, by linked group.
    settings: HashMap<*const Chunk, Option<LinkedSettings>>,
    /// The matrices of shadow casters, by object chunk.
    caster_matrices: HashMap<*const Chunk, Option<Matrix>>,
    /// The settings of extrusions, by the object chunk they extrude, including failed reads.
    extrusions: HashMap<*const Chunk, Option<extrusions::Settings>>,
    /// Path points and blend metadata lookups in clips, counted apart from the drawing.
    path_budget: Budget,
    /// Shadow and extrusion lookups in clips after reading the settings, and the numbers they
    /// found: a blend looks up its own, so that it costs the same in a read without the effects.
    shadow_budget: Budget,
    shadow_numbers: HashMap<*const Chunk, Option<u32>>,
}

#[derive(Clone)]
enum LinkedSettings {
    Blend { steps: BlendSteps, whole: bool },
    Shadow(shadows::Settings),
    Extrusion,
}

impl BlendRead {
    fn new(limits: crate::Limits, enabled: bool) -> Self {
        Self {
            enabled,
            effects: false,
            paths: HashMap::new(),
            numbers: HashMap::new(),
            settings: HashMap::new(),
            caster_matrices: HashMap::new(),
            extrusions: HashMap::new(),
            path_budget: Budget::new(limits),
            shadow_budget: Budget::new(limits),
            shadow_numbers: HashMap::new(),
        }
    }

    /// Makes the lookups that follow count for the shadows and extrusions, or for the blends again.
    fn swap_shadow_lookups(&mut self) {
        std::mem::swap(&mut self.path_budget, &mut self.shadow_budget);
        std::mem::swap(&mut self.numbers, &mut self.shadow_numbers);
    }
}

/// The drawings of vector patterns (R107).
#[derive(Default)]
struct Vectors<'b> {
    /// The `vpat` chunks not yet looked at, in file order, and those looked at by pattern id. As
    /// with `bmp ` chunks, none is looked at past the last one a fill names.
    list: std::vec::IntoIter<&'b Chunk>,
    chunks: HashMap<u32, &'b Chunk>,
    /// The drawings read, by pattern id.
    read: HashMap<u32, VectorDrawing>,
    /// The ids of those whose losses count in [`Ctx::left_out`], in the order they were counted.
    counted: Vec<u32>,
    /// The ids of the drawings that shapes in linked groups show, by where the drawing's objects
    /// are: [`Vectors::read`] keeps them there.
    linked: HashMap<*const Vec<Object>, u32>,
}

impl Vectors<'_> {
    /// Counts the losses of pattern `id` in `left_out`, unless they count already.
    fn count(&mut self, id: u32, left_out: &mut LeftOut) {
        let Some(read) = self.read.get_mut(&id) else { return };
        if !read.counted {
            read.counted = true;
            self.counted.push(id);
            left_out.add(&read.left_out);
        }
    }

    /// [`Vectors::count`] for the pattern of `drawing`, which a shape in a linked group keeps.
    fn count_kept(&mut self, drawing: &Arc<Vec<Object>>, left_out: &mut LeftOut) {
        if let Some(&id) = self.linked.get(&Arc::as_ptr(drawing)) {
            self.count(id, left_out);
        }
    }
}

/// The drawing of a vector pattern as it was read.
struct VectorDrawing {
    /// `None` for one that can't be read.
    objects: Option<Arc<Vec<Object>>>,
    /// The objects the drawing lost, and whether [`Ctx::left_out`] counts them.
    left_out: LeftOut,
    counted: bool,
}

/// The link table (R113, R115), and the objects it names by their `spnd` numbers.
struct LinkTable<'b> {
    /// The table, if the drawing has one.
    chunk: Option<&'b Chunk>,
    /// Its links, once a text on a path or a blend has read them, for each of [`Reads`]: `None`
    /// inside when it has more than the chunk limit left at that time. A blend that read them
    /// earlier does not give a text links that a read without blends would refuse.
    links: [Option<Option<Links>>; 2],
    /// Whether the links fit in the chunk limit left when a blend first asked for them, which is
    /// checked apart from an earlier read for a shadow. `None` before that.
    fit_blends: Option<bool>,
    /// The texts and paths of the links, by number, the first object with each, as the drawing and
    /// as the blends find them ([`Reads`]): each may read numbers that the other has no bytes for.
    /// They are looked for the first time a path is read.
    objects: [Option<HashMap<u32, LinkedObject<'b>>>; 2],
    /// The numbers of the texts among `objects`, by their lists.
    texts: HashMap<*const Chunk, u32>,
    /// The paths read for text, by number; `None` for one that can't be read.
    text_lines: HashMap<u32, Option<TextLine>>,
    /// For each of those paths, the matrix of its object and whether text can lie along it there.
    own_places: HashMap<*const Geometry, (Matrix, bool)>,
    /// The paragraph objects imported as rectangular frames, in drawing order.
    paragraph_frames: Vec<&'b Chunk>,
    /// The frames already recorded, including from clips reused by another object.
    seen_paragraph_frames: HashSet<*const Chunk>,
}

impl<'b> LinkTable<'b> {
    fn new(chunk: Option<&'b Chunk>) -> Self {
        // A drawing without a table has no links that were not read.
        let links = [(); 2].map(|()| chunk.is_none().then(|| Some(Links { whole: true, ..Links::default() })));
        LinkTable {
            chunk,
            links,
            fit_blends: None,
            objects: [None, None],
            texts: HashMap::new(),
            text_lines: HashMap::new(),
            own_places: HashMap::new(),
            paragraph_frames: Vec::new(),
            seen_paragraph_frames: HashSet::new(),
        }
    }

    /// Forgets frames first recorded while reading artwork that was discarded.
    fn discard_paragraph_frames(&mut self, checkpoint: usize) {
        for frame in self.paragraph_frames.drain(checkpoint..) {
            self.seen_paragraph_frames.remove(&std::ptr::from_ref(frame));
        }
    }
}

/// An object that the link table names.
#[derive(Clone, Copy)]
struct LinkedObject<'b> {
    list: &'b Chunk,
    /// The innermost linked or clipped group it is in.
    group: Option<*const Chunk>,
    /// The first object with its number that no linked group is around, which a blend can follow.
    outside: Option<&'b Chunk>,
}

/// A path that text is set along, as its object gives it.
#[derive(Clone)]
struct TextLine {
    geometry: Arc<Geometry>,
    matrix: Matrix,
    closed: bool,
    /// Whether it is of a kind whose start the sample files show: one subpath, or a whole ellipse.
    known: bool,
    /// Whether text can run along it where its own matrix places it ([`tiles::carries_text`]).
    carries: bool,
}

/// Text outlines by value: each outline a read compares gets the number of the first equal
/// outline seen, found by comparing values once. Past [`MAX_OUTLINE_VALUES`] distinct values, a
/// new outline takes a number of its own without comparing, and runs whose equal outlines come
/// from different records then stay apart. Every outline numbered is kept, so that its address is
/// never taken by another.
#[derive(Default)]
struct OutlineEq {
    numbers: HashMap<*const Outline, usize>,
    values: Vec<Rc<Outline>>,
    kept: Vec<Rc<Outline>>,
}

/// The most distinct text outline values compared by value: VectorCraft's own limit.
const MAX_OUTLINE_VALUES: usize = 256;

impl OutlineEq {
    /// Whether `a` and `b` are equal.
    fn equal(&mut self, a: &Rc<Outline>, b: &Rc<Outline>) -> bool {
        Rc::ptr_eq(a, b) || self.number(a) == self.number(b)
    }

    fn number(&mut self, o: &Rc<Outline>) -> usize {
        if let Some(&n) = self.numbers.get(&Rc::as_ptr(o)) {
            return n;
        }
        let found = if self.values.len() < MAX_OUTLINE_VALUES {
            self.values.iter().position(|v| {
                #[cfg(test)]
                OUTLINES_COMPARED.with(|count| count.set(count.get().saturating_add(1)));
                v == o
            })
        } else {
            None
        };
        let n = match found {
            Some(n) => n,
            None if self.values.len() < MAX_OUTLINE_VALUES => {
                self.values.push(o.clone());
                self.values.len() - 1
            }
            None => MAX_OUTLINE_VALUES + self.kept.len(),
        };
        self.numbers.insert(Rc::as_ptr(o), n);
        self.kept.push(o.clone());
        n
    }
}

/// The resolved appearance of characters, sharing an outline until a run needs its own copy.
#[derive(Clone)]
struct Look {
    font: Option<Arc<str>>,
    size: Option<f64>,
    weight: u16,
    italic: bool,
    fill: Option<Color>,
    outline: Option<Rc<Outline>>,
}

/// A chunk an object list keeps for itself.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Own {
    /// Its `loda` (or `lobj`).
    Loda,
    /// Its `flgs`, among its own chunks alone.
    Flags,
    /// Its `trfd`.
    Trfd,
    /// Its `txsm`, among its own chunks alone (R81).
    Txsm,
    /// Its `bbox`, among its own chunks alone (R95).
    Bounds,
    /// Its `ftil` (R107).
    FillMatrix,
}

impl Own {
    fn ids(self) -> &'static [&'static [u8; 4]] {
        match self {
            Own::Loda => &[b"loda", b"lobj"],
            Own::Flags => &[b"flgs"],
            Own::Trfd => &[b"trfd"],
            Own::Txsm => &[b"txsm"],
            Own::Bounds => &[b"bbox"],
            Own::FillMatrix => &[b"ftil"],
        }
    }
}

/// The most clipped groups read one inside another: VectorCraft's own limit.
const MAX_CLIP_DEPTH: usize = 64;

pub(crate) fn drawing(ix: &Index, budget: &mut Budget, warn: &mut Vec<Warning>, extent: Extent) -> Result<Blended, Error> {
    let root = ix.root().ok_or(Error::NotCdr)?;
    let version = ix.version();
    // A template whose `vrsn` chunk doesn't name a version read (R28).
    if version == 0 {
        return Err(Error::NotCdr);
    }
    // Versions 1 and 2 are `WL` files (R40); no source shows a RIFF file that names a version
    // before 3.
    if version < layout::OLDEST_RIFF {
        return Err(Error::Unsupported(BEFORE_3));
    }
    let p = layout::for_version(version).ok_or(Error::Version(version))?;
    let mut found = Found::default();
    collect(ix, root, &mut found);
    let page_size = found.mcfg.and_then(|c| page_size(ix.data(c), &p));
    // Before version 7 a `LIST stlt` holds chunks, not the style table (R4).
    let styles = match found.stlt {
        Some(c) if version >= 700 => Styles::read(ix.data(c), version, budget)?.ok_or(()),
        _ => Ok(Styles::default()),
    };
    let mut cx = Ctx {
        ix,
        p,
        blends: BlendRead { effects: extent == Extent::Effects, ..BlendRead::new(budget.limits, extent != Extent::Drawing) },
        budget,
        warn,
        fill_chunks: HashMap::new(),
        outline_chunks: HashMap::new(),
        fills: HashMap::new(),
        outlines: HashMap::new(),
        heads: Heads { list: std::mem::take(&mut found.heads).into_iter(), ..Heads::default() },
        bitmap_list: std::mem::take(&mut found.bitmaps),
        bitmap_next: 0,
        bitmap_chunks: HashMap::new(),
        bitmaps: HashMap::new(),
        mono_shown: HashMap::new(),
        pattern_list: std::mem::take(&mut found.patterns).into_iter(),
        pattern_chunks: HashMap::new(),
        patterns: HashMap::new(),
        vectors: Vectors { list: std::mem::take(&mut found.vectors).into_iter(), ..Vectors::default() },
        links: LinkTable::new(found.links),
        styles,
        clips: HashMap::new(),
        clip_holds: HashMap::new(),
        open_clips: Vec::new(),
        clip_cut: false,
        own: HashMap::new(),
        trfds: HashMap::new(),
        left_out: LeftOut::default(),
        dropped: 0,
        misplaced: 0,
        texts: HashMap::new(),
        texts_kept: 0,
        texts_unkept: HashMap::new(),
        font_names: HashMap::new(),
        font_ids: HashMap::new(),
        json_fonts: HashMap::new(),
        font_chunks: Vec::new(),
        outline_eq: OutlineEq::default(),
    };
    // Text is read from version 7 (R81), whose `font` records name its fonts (R85); they are read
    // when the first text object is.
    if (text::FIRST..text::AFTER).contains(&version) {
        cx.font_chunks = std::mem::take(&mut found.fonts);
    }
    for g in found.clpt.iter().flat_map(|c| ix.children(c)).filter(|g| g.is_list(b"grp ")) {
        if let Some(id) = spnd(ix, &p, g, Reads::Drawing)
            && let std::collections::hash_map::Entry::Vacant(e) = cx.clips.entry(id)
        {
            e.insert(g);
        }
    }
    for c in found.fills {
        if let Some(id) = ix.record_id(c) {
            cx.fill_chunks.entry(id).or_insert(FillChunk { chunk: c, kind: None });
        }
    }
    for c in found.outlines {
        if let Some(id) = ix.record_id(c) {
            cx.outline_chunks.entry(id).or_insert(c);
        }
    }
    let mut guides = found.guid.map(|c| guid_chunk(ix.data(c), &cx.p, cx.budget, cx.warn)).unwrap_or_default();
    let mut pages = Vec::new();
    let mut master = Vec::new();
    let mut blends = Vec::new();
    let mut paths = Vec::new();
    let mut shadows: Vec<DropShadow> = Vec::new();
    let mut extrusions: Vec<Extrusion> = Vec::new();
    for page in &found.pages {
        ix.check_source()?;
        let is_master = flags(ix, page).is_some_and(|f| f[2] != 0);
        let size = cx.page_size(page);
        let mut layers = Vec::new();
        for list in page_layers(ix, page) {
            let paragraph_checkpoint = cx.links.paragraph_frames.len();
            let (mut layer, chains) = cx.layer(list);
            let location = if is_master {
                guides.append(&mut layer.guides);
                if layer.objects.is_empty() || layer.kind == LayerKind::Grid {
                    cx.links.discard_paragraph_frames(paragraph_checkpoint);
                    // The blends, drop shadows and extrusions go with the layer.
                    for _ in 0..chains
                        .iter()
                        .map(|chain| chain.steps.len() + usize::from(chain.shadow.is_some()) + usize::from(chain.extrusion.is_some()))
                        .sum::<usize>()
                    {
                        cx.leave_out_linked();
                    }
                    continue;
                }
                let location = BlendLayer::Master(master.len());
                master.push(layer);
                location
            } else {
                if layer.objects.is_empty() && layer.guides.is_empty() && layer.kind != LayerKind::Drawing {
                    cx.links.discard_paragraph_frames(paragraph_checkpoint);
                    continue;
                }
                let location = BlendLayer::Page { page: pages.len(), layer: layers.len() };
                layers.push(layer);
                location
            };
            for chain in chains {
                let LocalChain { parents, first, steps, paths: chain_paths, shadow, extrusion } = chain;
                if let Some(s) = shadow {
                    shadows.push(DropShadow { layer: location, parents, object: first, ..*s });
                } else if let Some(x) = extrusion {
                    extrusions.push(Extrusion { layer: location, parents, object: first, ..*x });
                } else {
                    blends.push(BlendChain { layer: location, parents, first, steps });
                    paths.push(chain_paths);
                }
            }
        }
        if !is_master {
            pages.push(Page { size, layers });
        }
    }
    ix.check_source()?;
    // The search for a path reads objects of every page, so it comes after what they take of the
    // limits.
    for (chain, paths) in blends.iter_mut().zip(paths) {
        for (steps, path) in chain.steps.iter_mut().zip(paths) {
            steps.path = path.and_then(|n| cx.blend_path(n));
        }
    }
    // A file of only a master page keeps it as its page.
    if pages.is_empty() && !master.is_empty() {
        pages.push(Page { size: None, layers: std::mem::take(&mut master) });
        for place in
            blends.iter_mut().map(|b| &mut b.layer).chain(shadows.iter_mut().map(|s| &mut s.layer)).chain(extrusions.iter_mut().map(|x| &mut x.layer))
        {
            if let BlendLayer::Master(layer) = *place {
                *place = BlendLayer::Page { page: 0, layer };
            }
        }
    }
    // The setting comes last, so what a data stream of its own inflates to does not take from the
    // drawing's share of the limits.
    let open_curves_filled = found.pref.map_or(Ok(None), |c| prefs::open_curves_filled(ix.data(c))).unwrap_or_else(|prefs::UnknownValue| {
        push(cx.warn, Warning::Damaged);
        None
    });
    cx.warn_shaped_paragraph_frames();
    let warnings = std::mem::take(cx.warn);
    let drawing = Drawing { version, page_size, open_curves_filled, pages, master, guides, warnings, left_out: cx.left_out };
    Ok(Blended { drawing, blends, shadows, extrusions })
}

#[derive(Default)]
struct Found<'i> {
    fills: Vec<&'i Chunk>,
    outlines: Vec<&'i Chunk>,
    heads: Vec<&'i Chunk>,
    bitmaps: Vec<&'i Chunk>,
    patterns: Vec<&'i Chunk>,
    vectors: Vec<&'i Chunk>,
    mcfg: Option<&'i Chunk>,
    pref: Option<&'i Chunk>,
    guid: Option<&'i Chunk>,
    stlt: Option<&'i Chunk>,
    clpt: Vec<&'i Chunk>,
    pages: Vec<&'i Chunk>,
    fonts: Vec<&'i Chunk>,
    links: Option<&'i Chunk>,
}

/// The id in the `spnd` chunk of an object or group list (R46).
fn spnd(ix: &Index, p: &Profile, list: &Chunk, reads: Reads) -> Option<u32> {
    spnd_id(ix, ix.children(list).iter().find(|c| &c.id == b"spnd")?, p, reads)
}

/// The id a `spnd` chunk holds: a u16 in files of 16-bit fields (R46).
fn spnd_id(ix: &Index, c: &Chunk, p: &Profile, reads: Reads) -> Option<u32> {
    if p.short { ix.prefix(reads, c).map(u16::from_le_bytes).map(u32::from) } else { ix.prefix(reads, c).map(u32::from_le_bytes) }
}

/// Every fill, outline, arrowhead, bitmap, `bmpf` and `vpat` pattern, `font` record, `LIST clpt`
/// and page in file order, and the first `mcfg`, `pref`, `guid`, `lnkt` and `LIST stlt`; pages are
/// not looked into.
fn collect<'i>(ix: &'i Index, root: &'i Chunk, found: &mut Found<'i>) {
    let mut stack: Vec<&Chunk> = ix.children(root).iter().rev().collect();
    while let Some(c) = stack.pop() {
        match &c.id {
            b"fild" | b"fill" => found.fills.push(c),
            b"outl" => found.outlines.push(c),
            b"arrw" | b"arrx" => found.heads.push(c),
            b"bmp " => found.bitmaps.push(c),
            b"bmpf" => found.patterns.push(c),
            b"vpat" => found.vectors.push(c),
            b"mcfg" => found.mcfg = found.mcfg.or(Some(c)),
            b"pref" => found.pref = found.pref.or(Some(c)),
            b"guid" => found.guid = found.guid.or(Some(c)),
            b"lnkt" => found.links = found.links.or(Some(c)),
            b"font" => found.fonts.push(c),
            // Before version 7 the list holds chunks, which are looked through.
            _ if c.is_list(b"stlt") => {
                found.stlt = found.stlt.or(Some(c));
                stack.extend(ix.children(c).iter().rev());
            }
            _ if c.is_list(b"clpt") => found.clpt.push(c),
            _ if c.is_list(b"page") => found.pages.push(c),
            _ => stack.extend(ix.children(c).iter().rev()),
        }
    }
}

/// The page size in `mcfg` (R10); in version 3 the distance between the page's two corners, after
/// 2 bytes (R38).
fn page_size(b: &[u8], p: &Profile) -> Option<(f64, f64)> {
    let mut r = Rd::at(b, p.mcfg_skip);
    if p.mcfg_corners {
        r.skip(2)?;
        let (x0, y0, x1, y1) = (records::coord(&mut r, p)?, records::coord(&mut r, p)?, records::coord(&mut r, p)?, records::coord(&mut r, p)?);
        return sane_size(x1 - x0, y1 - y0);
    }
    sane_size(records::coord(&mut r, p)?, records::coord(&mut r, p)?)
}

fn sane_size(w: f64, h: f64) -> Option<(f64, f64)> {
    let (w, h) = (w.abs(), h.abs());
    (w > 0.0 && h > 0.0).then_some((w, h))
}

/// The version 7 `guid` chunk (R23): two counts, then 40-byte records laid out as argument 16000.
/// Each guideline counts toward the objects a read maps; past them the rest are left out.
fn guid_chunk(b: &[u8], p: &Profile, budget: &mut Budget, warn: &mut Vec<Warning>) -> Vec<Guideline> {
    let mut r = Rd::new(b);
    let Some(n) = r.u32() else { return Vec::new() };
    let _again = r.u32();
    let fits = r.left() / 40;
    if n as usize > fits {
        push(warn, Warning::Damaged);
    }
    let n = (n as usize).min(fits);
    let mut out = Vec::new();
    for i in 0..n {
        if !budget.take_object() {
            push(warn, Warning::TooDeep);
            break;
        }
        out.extend(b.get(8 + i * 40..8 + (i + 1) * 40).and_then(|g| guideline(g, p)));
    }
    out
}

/// A guideline record (R23): 12 bytes, the angle in millionths of a degree, then a point.
fn guideline(b: &[u8], p: &Profile) -> Option<Guideline> {
    if p.short {
        return None;
    }
    let mut r = Rd::at(b, 12);
    let angle = f64::from(r.i32()?) / 1_000_000.0;
    let at = Pt { x: records::coord(&mut r, p)?, y: records::coord(&mut r, p)? };
    Some(Guideline { at, angle, hidden: false })
}

/// Marks the guidelines from `from` on hidden when `flags` hide what holds them.
fn hide_guides(guides: &mut [Guideline], from: usize, flags: Flags) {
    if flags.hidden {
        for g in guides.iter_mut().skip(from) {
            g.hidden = true;
        }
    }
}

/// A list's flags (R19): four bytes.
fn flags(ix: &Index, list: &Chunk) -> Option<[u8; 4]> {
    flgs_bytes(ix, ix.children(list).iter().find(|c| &c.id == b"flgs")?)
}

/// The four bytes of a `flgs` chunk.
fn flgs_bytes(ix: &Index, c: &Chunk) -> Option<[u8; 4]> {
    ix.data(c).get(..4)?.try_into().ok()
}

/// Whether group `g` holds an object (a list other than a group), in it or in a group inside it,
/// or a group past the depth limit, whose chunks were not read, or one that lost chunks that may
/// have been objects to damage or a limit. Its own chunks (`spnd`, flags) are not objects, and
/// neither is a guideline whose `loda` record and line read without damage. A record in a data
/// stream (version 16 on) is not read for this, and its object counts. The second value says
/// whether it holds such a guideline. Each chunk is looked at once.
fn holds_objects(ix: &Index, p: &Profile, limits: &crate::Limits, g: &Chunk) -> (bool, bool) {
    let guideline = |list: &Chunk| {
        let mut warn = Vec::new();
        own_loda(ix, list)
            .filter(|l| !l.in_stream())
            .and_then(|l| records::loda(ix.data(l), p, limits, &mut warn))
            .is_some_and(|l| l.kind == GUIDELINE && l.arg(ARG_GUIDE).and_then(|b| guideline(b, p)).is_some())
            && warn.is_empty()
    };
    let mut guidelines = false;
    let mut stack = vec![g];
    while let Some(c) = stack.pop() {
        if ix.is_cut(c) || ix.lost_objects(c) {
            return (true, guidelines);
        }
        for child in ix.children(c).iter().filter(|child| child.id == crate::riff::LIST) {
            if child.is_list(b"grp ") {
                stack.push(child);
            } else if child.is_list(b"obj ") && guideline(child) {
                guidelines = true;
            } else {
                return (true, guidelines);
            }
        }
    }
    (false, guidelines)
}

/// Whether a layer, group or object list is hidden (bit 0x01 of byte 1) or locked (bit 0x10 of
/// byte 0) (R19).
fn state(ix: &Index, list: &Chunk) -> Flags {
    flags(ix, list).map_or(Flags::default(), flag_bits)
}

/// What a list's four flag bytes say, as [`state`] reads them.
fn flag_bits([b0, b1, _, _]: [u8; 4]) -> Flags {
    Flags { hidden: b1 & 0x01 != 0, locked: b0 & 0x10 != 0 }
}

/// `o` with `f` added to its own flags: the objects of a group left ungrouped keep the group's.
fn inherit(o: &mut Object, f: Flags) {
    let own = match o {
        Object::Shape(s) => &mut s.flags,
        Object::Image(i) => &mut i.flags,
        Object::Text(t) => &mut t.flags,
        Object::Group { flags, .. } => flags,
        Object::Clip { container, .. } => &mut container.flags,
    };
    own.hidden |= f.hidden;
    own.locked |= f.locked;
}

/// What a layer's object type makes it (R19): 11 a grid, 12 guides, 17 the desktop, any other a
/// drawing layer. Version 3 counts its types from 0, one less (R32).
fn layer_kind_of_type(kind: u32, types_from_zero: bool) -> LayerKind {
    match kind.saturating_add(u32::from(types_from_zero)) {
        11 => LayerKind::Grid,
        12 => LayerKind::Guides,
        17 => LayerKind::Desktop,
        _ => LayerKind::Drawing,
    }
}

/// What a layer's flags make it, for a layer without an object type of its own (R19). The low
/// four bits of byte 0 hold the kind: 0x0a guides, or a grid with bit 0x10 set (versions 7 to 13
/// also flag them 0x02); 0x08 the desktop when byte 2 is set, a drawing layer when it is clear.
/// Versions 7 to 13 may flag the master page's desktop layer 0 with bytes 1 and 2 set. Bit 0x10
/// alone does not make a grid.
fn layer_kind(f: [u8; 4], version_below_14: bool) -> LayerKind {
    let [b0, b1, b2, _] = f;
    let grid_bit = b0 & 0x10 != 0;
    match b0 & 0x0f {
        0x0a if grid_bit => LayerKind::Grid,
        0x0a => LayerKind::Guides,
        0x02 if version_below_14 && grid_bit => LayerKind::Grid,
        0x02 if version_below_14 => LayerKind::Guides,
        0x08 if b2 != 0 => LayerKind::Desktop,
        0 if version_below_14 && b1 == 1 && b2 == 1 => LayerKind::Desktop,
        _ => LayerKind::Drawing,
    }
}

/// The first chunk of one of `ids` that a page, layer or object keeps for itself: among its own
/// chunks, or in its `lgob` list and the `trfl` list there (R22).
fn own_chunk<'i>(ix: &'i Index, list: &'i Chunk, ids: &[&[u8; 4]]) -> Option<&'i Chunk> {
    find_own(ix, list, ids, true, || true).flatten()
}

/// The first chunk of one of `ids` among `list`'s own chunks, and when `nested` also in its `lgob`
/// list and the `trfl` list there, as [`own_chunk`] finds it. `visit` is asked before each chunk
/// the search looks at, and the search stops with `None` when it answers `false`.
fn find_own<'i>(ix: &'i Index, list: &'i Chunk, ids: &[&[u8; 4]], nested: bool, mut visit: impl FnMut() -> bool) -> Option<Option<&'i Chunk>> {
    // The lists being looked through, outermost first, each with the next chunk to look at, and
    // the innermost one's place.
    let mut stack: [(&'i [Chunk], usize); 3] = [(ix.children(list), 0), (&[], 0), (&[], 0)];
    let mut depth = 0;
    loop {
        let Some(top) = stack.get_mut(depth) else { return Some(None) };
        let chunks: &'i [Chunk] = top.0;
        let Some(c) = chunks.get(top.1) else {
            if depth == 0 {
                return Some(None);
            }
            depth -= 1;
            continue;
        };
        top.1 += 1;
        if !visit() {
            return None;
        }
        if ids.contains(&&c.id) {
            return Some(Some(c));
        }
        if nested && depth < 2 && (c.is_list(b"lgob") || c.is_list(b"trfl")) {
            depth += 1;
            if let Some(next) = stack.get_mut(depth) {
                *next = (ix.children(c), 0);
            }
        }
    }
}

/// The `loda` (or `lobj`) a page, layer or object keeps for itself.
fn own_loda<'i>(ix: &'i Index, list: &'i Chunk) -> Option<&'i Chunk> {
    own_chunk(ix, list, &[b"loda", b"lobj"])
}

/// A page's layer lists in file order: its own, and those in the lists it holds, such as the
/// `gobj` list of files of versions 7 to 13 (R22).
fn page_layers<'i>(ix: &'i Index, page: &'i Chunk) -> Vec<&'i Chunk> {
    let mut out = Vec::new();
    let mut stack: Vec<&Chunk> = ix.children(page).iter().rev().collect();
    while let Some(c) = stack.pop() {
        if c.is_list(b"layr") {
            out.push(c);
        } else if c.id == crate::riff::LIST && !c.is_list(b"lgob") {
            stack.extend(ix.children(c).iter().rev());
        }
    }
    out
}

/// The matrices of the linked groups around an object (R95).
#[derive(Clone, Copy)]
struct Around {
    /// Whether there are any.
    linked: bool,
    matrix: Matrix,
    /// Whether any of those groups has a matrix other than the identity.
    has_matrix: bool,
    /// Whether the matrix of each of those groups was read.
    read: bool,
}

/// A chain identified relative to the object list that holds it.
struct LocalChain {
    parents: Vec<usize>,
    first: usize,
    steps: Vec<BlendSteps>,
    /// The number of the object whose path each of `steps` follows. The paths are read after the
    /// pages.
    paths: Vec<Option<u32>>,
    /// The drop shadow of the object at `first`, which has no steps. Its place in the drawing is
    /// filled in once it is in its layer.
    shadow: Option<Box<DropShadow>>,
    /// The live extrusion of the object at `first`, which has no steps. Its place in the drawing
    /// is filled in once it is in its layer.
    extrusion: Option<Box<Extrusion>>,
}

impl LocalChain {
    /// Moves the chain into a containing group or clip at `index`.
    fn nest(&mut self, index: usize) {
        self.parents.insert(0, index);
    }

    /// Moves the chain into a list with `offset` objects already in it.
    fn shift(&mut self, offset: usize) {
        match self.parents.first_mut() {
            Some(parent) => *parent += offset,
            None => self.first += offset,
        }
    }

    /// Adds the flags of a group whose objects are added directly to another list.
    fn inherit(&mut self, flags: Flags) {
        if self.parents.is_empty() {
            for own in self
                .steps
                .iter_mut()
                .map(|s| &mut s.flags)
                .chain(self.shadow.iter_mut().map(|s| &mut s.flags))
                .chain(self.extrusion.iter_mut().map(|x| &mut x.flags))
            {
                own.hidden |= flags.hidden;
                own.locked |= flags.locked;
            }
        }
    }
}

/// One frame of the object walk: a list's chunks, the next one to look at, and the objects so far.
struct Frame<'i> {
    chunks: &'i [Chunk],
    next: usize,
    objects: Vec<Object>,
    /// Whether its objects form a group in the frame below.
    group: bool,
    /// What a linked group does with its objects once they are read; `None` for other lists.
    linked: Option<Linked>,
    /// The group's own flags.
    flags: Flags,
    /// The first of the guidelines read inside it.
    guides_from: usize,
    /// What places its objects after their own transforms: the matrices of the version 3 groups
    /// around them (R33). The identity in other versions, whose objects hold their whole transform.
    outer: Matrix,
    /// The matrices of the linked groups its objects are in (R95), which are applied when each of
    /// those groups ends.
    around: Around,
    /// Whether an object in it, or in a list inside it, was left out or may not lie where the file
    /// puts it, points of it missing or a matrix that places it unread. What a container clips
    /// does not count, nor does damage elsewhere in the file.
    partial: bool,
    /// The list that the last of `objects` was read from, when it is one object.
    last: Option<&'i Chunk>,
    /// Whether something after `last` breaks adjacency for a blend.
    skipped: bool,
    /// Whether the list lost chunks that may have been objects while the file was indexed. Where
    /// they lay among the others is not known, so none of its objects are known to be adjacent.
    gaps: bool,
    /// Whether the list, or a list in it, lost such chunks. One without objects may have had some.
    lost: bool,
    /// The blend that runs from `last` to the next object, once that one is read (R113).
    blend: Option<OpenBlend>,
    chains: Vec<LocalChain>,
    /// The last chain between objects directly in this frame, by index in `chains`.
    last_chain: Option<usize>,
}

impl<'i> Frame<'i> {
    /// A frame of the objects of `chunks`, whose list forms no group.
    fn new(chunks: &'i [Chunk], guides_from: usize, outer: Matrix, around: Around) -> Self {
        Frame {
            chunks,
            next: 0,
            objects: Vec::new(),
            group: false,
            linked: None,
            flags: Flags::default(),
            guides_from,
            outer,
            around,
            partial: false,
            last: None,
            skipped: false,
            gaps: false,
            lost: false,
            blend: None,
            chains: Vec::new(),
            last_chain: None,
        }
    }
}

/// A blend whose first object is read and whose second one is not yet.
struct OpenBlend {
    steps: BlendSteps,
    /// The number of its second object, when the link table names it. Otherwise that is the next
    /// object of the list.
    second: Option<u32>,
    /// The number of the object whose path it follows.
    path: Option<u32>,
}

impl<'a, 'b> Ctx<'a, 'b> {
    fn page_size(&mut self, page: &Chunk) -> Option<(f64, f64)> {
        own_loda(self.ix, page)
            .and_then(|c| records::loda(self.ix.data(c), &self.p, &self.budget.limits, self.warn))
            .and_then(|l| l.arg(ARG_PAGE_SIZE).and_then(|b| self.size_arg(b)))
    }

    fn size_arg(&self, b: &[u8]) -> Option<(f64, f64)> {
        let mut r = Rd::new(b);
        sane_size(records::coord(&mut r, &self.p)?, records::coord(&mut r, &self.p)?)
    }

    fn layer(&mut self, list: &Chunk) -> (Layer, Vec<LocalChain>) {
        let ix = self.ix;
        let loda = own_loda(ix, list).and_then(|c| records::loda(ix.data(c), &self.p, &self.budget.limits, self.warn));
        // The layer's own object type says what it is; its flags, only when it has none (R19).
        let kind = match &loda {
            Some(l) => layer_kind_of_type(l.kind, self.p.types_from_zero),
            None => flags(ix, list).map_or(LayerKind::Drawing, |f| layer_kind(f, self.p.old_master_flags)),
        };
        let name = loda.and_then(|l| l.arg(ARG_NAME).map(|b| records::name(b, &self.p, self.warn))).unwrap_or_default();
        let mut guides = Vec::new();
        let around = Around { linked: false, matrix: Matrix::IDENTITY, has_matrix: false, read: true };
        let (objects, chains) = self.objects(list, &mut guides, around);
        let flags = state(ix, list);
        hide_guides(&mut guides, 0, flags);
        (Layer { name, kind, flags, objects, guides }, chains)
    }

    /// The objects of `list`, a layer or a clipped group, groups nested, front to back; guidelines
    /// go to `guides`. `around` is what the linked groups around a clipped group's container place
    /// its objects with later (R95).
    fn objects(&mut self, list: &Chunk, guides: &mut Vec<Guideline>, around: Around) -> (Vec<Object>, Vec<LocalChain>) {
        let ix = self.ix;
        let base = Frame::new(ix.children(list), guides.len(), Matrix::IDENTITY, around);
        let mut stack = vec![Frame { gaps: ix.lost_objects(list), ..base }];
        // Whether a list walked lost objects while the file was indexed. They count as objects not
        // mapped once the walk ends, so that a linked group they left empty still counts by kind.
        let mut lost = false;
        loop {
            if ix.check_source().is_err() {
                break;
            }
            let Some(top) = stack.last_mut() else { return (Vec::new(), Vec::new()) };
            let (here, outer, around) = (top.chunks, top.outer, top.around);
            let Some(c) = here.get(top.next) else {
                let Some(mut done) = stack.pop() else { return (Vec::new(), Vec::new()) };
                // A hidden group hides the guidelines inside it.
                hide_guides(guides, done.guides_from, done.flags);
                if done.group || stack.is_empty() {
                    self.drop_blend(&mut done);
                }
                let Some(parent) = stack.last_mut() else {
                    self.dropped += usize::from(lost);
                    return (done.objects, done.chains);
                };
                self.close(done, parent, guides);
                continue;
            };
            top.next += 1;
            // Every chunk of a clipped group counts, empty groups included, each time a container
            // names the group; past the limit the group is left out.
            if !self.open_clips.is_empty() && !self.budget.take_clipped_chunk() {
                push(self.warn, Warning::TooDeep);
                self.clip_cut = true;
                return (Vec::new(), Vec::new());
            }
            lost |= c.id == crate::riff::LIST && !c.is_list(b"obj ") && !c.is_list(b"lgob") && ix.lost_objects(c);
            if c.is_list(b"obj ") {
                let (dropped, misplaced) = (self.dropped, self.misplaced);
                let mut chains = Vec::new();
                match self.object(c, guides, &outer, around, &mut chains) {
                    Some(o) => {
                        top.partial |= ix.is_lossy(c) || self.misplaced > misplaced;
                        self.add(top, o, chains);
                    }
                    None => {
                        top.partial |= self.dropped > dropped;
                        top.skipped |= self.dropped > dropped;
                    }
                }
                // Past the limit while looking for what the object keeps for itself.
                if self.clip_cut {
                    return (Vec::new(), Vec::new());
                }
            } else if c.is_list(b"grp ") {
                // A group past the depth limit leaves out what it holds.
                if ix.is_cut(c) {
                    self.dropped += 1;
                }
                let own = self.group_placement(c);
                let flags = state(ix, c);
                let guides_from = guides.len();
                let frame = Frame::new(ix.children(c), guides_from, outer.after(&own), around);
                stack.push(Frame { group: true, flags, partial: ix.is_lossy(c), gaps: ix.lost_objects(c), lost: ix.lost_objects(c), ..frame });
            } else if c.is_list(b"lnkg") {
                // A linked group, such as the steps of a contour or the strokes of a brush (R95).
                let (dropped, misplaced) = (self.dropped, self.misplaced);
                if ix.is_cut(c) {
                    self.dropped += 1;
                }
                // `None` past the limit while looking for what the group keeps for itself.
                let Some(linked) = self.linked(c, around.matrix, dropped) else { return (Vec::new(), Vec::new()) };
                // Its box is one on the page, so a matrix not read around it counts too. With no
                // matrix of its own, the group's box is not read: what was misplaced is its matrix.
                let astray = self.misplaced > misplaced;
                let partial = ix.is_lossy(c) || astray || !around.read;
                let has_matrix = linked.matrix != Matrix::IDENTITY;
                let read = around.read && (has_matrix || !(ix.lost_own(c) || astray));
                let around = Around { linked: true, matrix: around.matrix.after(&linked.matrix), has_matrix: around.has_matrix || has_matrix, read };
                let own = self.group_placement(c);
                let flags = state(ix, c);
                let guides_from = guides.len();
                let frame = Frame::new(ix.children(c), guides_from, outer.after(&own), around);
                stack.push(Frame { group: true, linked: Some(linked), flags, partial, gaps: ix.lost_objects(c), lost: ix.lost_objects(c), ..frame });
            } else if c.id == crate::riff::LIST && !c.is_list(b"lgob") {
                // Other lists under a layer are looked through (R22).
                let cut = ix.is_cut(c);
                if cut {
                    self.dropped += 1;
                }
                // This list adds to its parent's objects and chains, using the same indices.
                let frame = Frame {
                    objects: std::mem::take(&mut top.objects),
                    chains: std::mem::take(&mut top.chains),
                    last: top.last,
                    skipped: top.skipped || top.gaps || cut || ix.lost_objects(c),
                    gaps: ix.lost_objects(c),
                    lost: ix.lost_objects(c),
                    blend: top.blend.take(),
                    last_chain: top.last_chain,
                    partial: ix.is_lossy(c),
                    ..Frame::new(ix.children(c), guides.len(), outer, around)
                };
                stack.push(frame);
            }
        }
        (Vec::new(), Vec::new())
    }

    /// Hands the objects and chains of `done` to the frame of the list around it.
    fn close(&mut self, mut done: Frame<'b>, parent: &mut Frame<'b>, guides: &mut [Guideline]) {
        parent.lost |= done.lost;
        if !done.group {
            let lost = parent.next.checked_sub(1).and_then(|i| parent.chunks.get(i)).is_some_and(|c| self.ix.lost_objects(c));
            parent.objects = done.objects;
            parent.chains = done.chains;
            parent.last = done.last;
            parent.skipped = done.skipped || lost || parent.gaps;
            parent.blend = done.blend;
            parent.last_chain = done.last_chain;
            parent.partial |= done.partial;
            return;
        }
        // Whether the list is a blend, a shadow or an extrusion, which hides no object from the
        // ones around it.
        let mut known = false;
        if let Some(linked) = &done.linked {
            if done.objects.is_empty() && self.dropped == linked.dropped && guides.len() == done.guides_from {
                let whole = self.blends.enabled && !done.lost;
                known = whole && self.blends.effects && self.shadow(parent, done.flags, linked.matrix).is_some();
                known = known || whole && self.blends.effects && self.open_extrusion(parent, done.flags).is_some();
                known = known || whole && self.open_blend(parent, done.flags).is_some();
                if !known {
                    self.leave_out_linked();
                    // A shadow or extrusion that is left out held no object, so the blends beside it
                    // join the same objects in every read.
                    known = whole && (self.is_shadow(parent) || self.is_extrusion(parent));
                }
                // The steps and other linked effects have no objects the placement can measure.
                done.partial = true;
            } else {
                let guides = guides.get_mut(done.guides_from..).unwrap_or_default();
                linked.place(&mut done.objects, guides, !done.partial, self.budget, self.warn);
            }
            // The outermost linked group has given its shapes their last place.
            if !parent.around.linked {
                let (vectors, left_out) = (&mut self.vectors, &mut self.left_out);
                tiles::settle(&mut done.objects, self.warn, |drawing| vectors.count_kept(drawing, left_out));
                settle_paths(&mut done.objects, &self.links.own_places, self.budget, self.warn);
            }
        }
        parent.partial |= done.partial;
        if done.objects.is_empty() {
            // An open blend can still join the next object in this list.
            parent.skipped |= (done.partial && !known) || done.linked.is_none();
            return;
        }
        // A group counts toward the objects a read maps. At the limit its objects stay in the
        // parent's list with the group's flags.
        if self.budget.take_object() {
            self.add(parent, Object::Group { objects: done.objects, flags: done.flags }, done.chains);
            return;
        }
        push(self.warn, Warning::TooDeep);
        for o in &mut done.objects {
            inherit(o, done.flags);
        }
        for chain in &mut done.chains {
            chain.inherit(done.flags);
        }
        self.drop_blend(parent);
        let offset = parent.objects.len();
        for chain in &mut done.chains {
            chain.shift(offset);
        }
        parent.objects.extend(done.objects);
        parent.chains.extend(done.chains);
        parent.last = None;
    }

    /// Counts a linked effect that is left out.
    fn leave_out_linked(&mut self) {
        push(self.warn, Warning::UnsupportedObjects);
        self.left_out.linked_groups += 1;
        self.dropped += 1;
    }

    /// Leaves out the blend that is waiting for its second object, if there is one.
    fn drop_blend(&mut self, frame: &mut Frame) {
        if frame.blend.take().is_some() {
            self.leave_out_linked();
        }
    }

    /// Adds the drop shadow that the linked group just read describes to the last object in `frame`
    /// (R116). `None` for another group, for a shadow whose settings are not read, and for one of an
    /// object that is not the last one or that linked groups with a matrix place.
    fn shadow(&mut self, frame: &mut Frame<'b>, flags: Flags, group_matrix: Matrix) -> Option<()> {
        let list = frame.chunks.get(frame.next.checked_sub(1)?)?;
        let caster = frame.last?;
        let object = frame.objects.len().checked_sub(1)?;
        let s = self.shadow_settings(list)?;
        if frame.around.has_matrix || !frame.around.read {
            return None;
        }
        self.blends.swap_shadow_lookups();
        let matrix = self.shadow_matrix(frame, list, caster, s.perspective.is_some());
        self.blends.swap_shadow_lookups();
        let matrix = matrix?;
        // Whether a linked group's matrix has placed its objects already is not known here (R95).
        if caster.is_list(b"lnkg") && matrix != Matrix::IDENTITY {
            return None;
        }
        let [a, b, c, d, _, _] = matrix.0;
        let offset = Matrix([a, b, c, d, 0.0, 0.0]).apply(s.offset);
        if !(offset.x.is_finite() && offset.y.is_finite()) {
            return None;
        }
        let [a, b, c, d, _, _] = group_matrix.0;
        // The reader leaves out the perspective fade and changes to a flat shadow's shape.
        if s.perspective.is_some() || [a, b, c, d] != [1.0, 0.0, 0.0, 1.0] {
            push(self.warn, Warning::UnsupportedObjects);
        }
        let shadow = DropShadow {
            layer: BlendLayer::Master(0),
            parents: Vec::new(),
            object: 0,
            offset,
            opacity: s.opacity,
            feather: s.feather,
            color: s.color,
            blend: s.blend.unwrap_or_default(),
            perspective: s.perspective,
            flags,
        };
        frame.chains.push(LocalChain {
            parents: Vec::new(),
            first: object,
            steps: Vec::new(),
            paths: Vec::new(),
            shadow: Some(Box::new(shadow)),
            extrusion: None,
        });
        Some(())
    }

    /// Adds the live extrusion that the linked group just read describes to the last object in
    /// `frame` (R120). `None` for another group, for an extrusion whose record is not read, for
    /// an object that is not the last one or is not a shape or text, and for one that linked groups
    /// with a matrix place.
    fn open_extrusion(&mut self, frame: &mut Frame<'b>, flags: Flags) -> Option<()> {
        let list = frame.chunks.get(frame.next.checked_sub(1)?)?;
        let caster = frame.last?;
        let object = frame.objects.len().checked_sub(1)?;
        // Only shapes and text have the object's own space that the vanishing point is read in.
        let matrix = match frame.objects.get(object) {
            Some(Object::Shape(s)) => s.matrix,
            Some(Object::Text(t)) => t.matrix,
            _ => return None,
        };
        self.extrusion_settings(list)?;
        if frame.around.has_matrix || !frame.around.read {
            return None;
        }
        self.blends.swap_shadow_lookups();
        let settings = self.extrusion_source(frame, list, caster);
        self.blends.swap_shadow_lookups();
        let s = settings?;
        // Paragraph text moves the scale of its matrix into its frame after reading its
        // `trfd`, so the point is taken into the space of the final matrix.
        let vanishing = extrusions::local_vanishing(&matrix, s.vanishing)?;
        let extrusion = Extrusion {
            layer: BlendLayer::Master(0),
            parents: Vec::new(),
            object: 0,
            vanishing,
            depth: s.depth,
            color: s.color,
            shade: s.shade,
            flags,
        };
        frame.chains.push(LocalChain {
            parents: Vec::new(),
            first: object,
            steps: Vec::new(),
            paths: Vec::new(),
            shadow: None,
            extrusion: Some(Box::new(extrusion)),
        });
        Some(())
    }

    /// The extrusion that the `trfd` of `caster` holds, once the link table agrees with `list`
    /// that it is the object just before it.
    fn extrusion_source(&mut self, frame: &Frame<'b>, list: &'b Chunk, caster: &'b Chunk) -> Option<extrusions::Settings> {
        let number = self.number(list)?;
        let links = self.links(Reads::Blends)?;
        let whole = links.extrusions_whole();
        match number.and_then(|n| links.extrusions.get(&n).copied()) {
            Some(Some(n)) if self.number(caster)? == Some(n) => {}
            Some(_) => return None,
            // The part of the table that was not read, or an object that was lost, may be the one
            // that is extruded. Without a link, the object is the one just before the group.
            None if frame.skipped || frame.gaps || !whole || frame.blend.is_some() => return None,
            None => {}
        }
        let key = std::ptr::from_ref(caster);
        if let Some(settings) = self.blends.extrusions.get(&key) {
            return settings.clone();
        }
        let Some(c) = self.blend_chunk(caster, Own::Trfd.ids(), true)? else {
            self.blends.extrusions.insert(key, None);
            return None;
        };
        let ix = self.ix;
        let settings = extrusions::settings(ix.data_for(Reads::Blends, c), &self.p, self.warn);
        self.blends.extrusions.insert(key, settings.clone());
        settings
    }

    /// The matrix `caster` keeps for itself, once it is known to cast the shadow of linked group
    /// `list`. `falls_away` is a shadow with a perspective.
    fn shadow_matrix(&mut self, frame: &Frame<'b>, list: &'b Chunk, caster: &'b Chunk, falls_away: bool) -> Option<Matrix> {
        let number = self.number(list)?;
        let links = self.links(Reads::Blends)?;
        let whole = links.whole;
        match number.and_then(|n| links.shadows.get(&n).copied()) {
            Some(Some(n)) if self.number(caster)? == Some(n) => {}
            Some(_) => return None,
            // The part of the table that was not read, or an object that was lost, may be the one
            // that casts it. A shadow that falls away needs the link, which tells it from an inner
            // shadow, listed before its object.
            None if frame.skipped || frame.gaps || !whole || frame.blend.is_some() || falls_away => return None,
            // Without a link, the shadow's object is the one just before it.
            None => {}
        }
        let key = std::ptr::from_ref(caster);
        if let Some(&matrix) = self.blends.caster_matrices.get(&key) {
            return matrix;
        }
        let matrix = self.blend_chunk(caster, Own::Trfd.ids(), true).and_then(|c| match c {
            Some(c) => records::trfd(self.ix.data_for(Reads::Blends, c), &self.p),
            // It may have been among the chunks lost.
            None if self.ix.lost_own(caster) => None,
            None => Some(Matrix::IDENTITY),
        });
        self.blends.caster_matrices.insert(key, matrix);
        matrix
    }

    /// Whether the linked group just read in `frame` is a drop shadow after an object, whatever casts
    /// it. Before the first object there is no blend to keep, and its settings are not looked up.
    fn is_shadow(&mut self, frame: &Frame<'b>) -> bool {
        let list = frame.last.and(frame.next.checked_sub(1)).and_then(|i| frame.chunks.get(i));
        list.is_some_and(|list| self.shadow_settings(list).is_some())
    }

    /// Whether the linked group just read in `frame` is an extrusion after an object, whatever its
    /// record holds. Before the first object there is no blend to keep, and its settings are not
    /// looked up.
    fn is_extrusion(&mut self, frame: &Frame<'b>) -> bool {
        let list = frame.last.and(frame.next.checked_sub(1)).and_then(|i| frame.chunks.get(i));
        list.is_some_and(|list| self.extrusion_settings(list).is_some())
    }

    fn shadow_settings(&mut self, list: &'b Chunk) -> Option<shadows::Settings> {
        match self.linked_settings(list)? {
            LinkedSettings::Shadow(settings) => Some(settings),
            LinkedSettings::Blend { .. } | LinkedSettings::Extrusion => None,
        }
    }

    fn extrusion_settings(&mut self, list: &'b Chunk) -> Option<()> {
        match self.linked_settings(list)? {
            LinkedSettings::Extrusion => Some(()),
            _ => None,
        }
    }

    /// Starts a blend at the last object in `frame` if the linked group just read describes one
    /// (R113). The blend waits for its second object.
    fn open_blend(&mut self, frame: &mut Frame<'b>, flags: Flags) -> Option<()> {
        let list = frame.chunks.get(frame.next.checked_sub(1)?)?;
        let first = frame.last?;
        let (mut steps, whole) = self.blend_settings(list)?;
        self.drop_blend(frame);
        steps.flags = flags;
        let links = self.blend_links()?;
        let (table_whole, empty) = (links.whole, links.blends.is_empty());
        // A number that is there and can't be read leaves the blend out, whatever the table holds.
        let number = self.number(list)?;
        let link = if empty { None } else { number.and_then(|n| self.links(Reads::Blends)?.blends.get(&n).copied()) };
        let second = match link {
            Some(link) => {
                let [a, b] = link.ends;
                match self.number(first)? {
                    Some(n) if n == a => Some(b),
                    Some(n) if n == b => Some(a),
                    _ => return None,
                }
            }
            // The part of the table that was not read, or an object that was lost, may be one of its
            // two.
            None if frame.skipped || frame.gaps || !table_whole => return None,
            // Without an entry in the link table, its objects are the ones just before and after it.
            None => None,
        };
        let path = link.and_then(|l| l.path);
        // How the steps are spread along a path, and whether they turn with it, is not read.
        if !whole || link.is_some_and(|l| l.along) {
            push(self.warn, Warning::UnsupportedObjects);
        }
        frame.skipped = false;
        frame.blend = Some(OpenBlend { steps, second, path });
        Some(())
    }

    fn blend_settings(&mut self, list: &'b Chunk) -> Option<(BlendSteps, bool)> {
        match self.linked_settings(list)? {
            LinkedSettings::Blend { steps, whole } => Some((steps, whole)),
            LinkedSettings::Shadow(_) | LinkedSettings::Extrusion => None,
        }
    }

    /// Reads the settings once per linked group.
    fn linked_settings(&mut self, list: &'b Chunk) -> Option<LinkedSettings> {
        let key = std::ptr::from_ref(list);
        if let Some(settings) = self.blends.settings.get(&key) {
            return settings.clone();
        }
        let settings = self.decode_linked_settings(list);
        self.blends.settings.insert(key, settings.clone());
        settings
    }

    /// The settings of a blend (R113), drop shadow (R116) or extrusion (R120).
    fn decode_linked_settings(&mut self, list: &'b Chunk) -> Option<LinkedSettings> {
        let (ix, version) = (self.ix, self.ix.version());
        if version < blends::FIRST && !self.blends.effects {
            return None;
        }
        let c = self.blend_chunk(list, Own::Loda.ids(), true)??;
        let loda = records::loda(ix.data_for(Reads::Blends, c), &self.p, &self.budget.limits, self.warn)?;
        match loda.kind {
            blends::KIND if version >= blends::FIRST => {
                // A record with both an object number and a nonempty style describes an ordinary object.
                let styled = loda.arg(ARG_STYLE_TEXT).is_some_and(|b| !blends::style_is_empty(b));
                if styled && loda.arg(ARG_NUMBER).is_some() {
                    return None;
                }
                let (steps, whole) = blends::settings(loda.arg(ARG_EFFECT)?, version)?;
                Some(LinkedSettings::Blend { steps, whole })
            }
            shadows::KIND => {
                // What a shadow says of its color concerns only a read that returns it.
                let mut unused = Vec::new();
                let warn = if self.blends.effects { &mut *self.warn } else { &mut unused };
                shadows::settings(loda.arg(ARG_EFFECT)?, &self.p, warn).map(LinkedSettings::Shadow)
            }
            // The settings of an extrusion are in the `trfd` of the object it extrudes (R120).
            extrusions::KIND if version >= extrusions::FIRST => Some(LinkedSettings::Extrusion),
            _ => None,
        }
    }

    /// The `spnd` number the link table uses (R113), if present. The outer `None` means the
    /// metadata lookup reached a limit, or the chunk is too short or is in a data stream
    /// that can't be read.
    fn number(&mut self, list: &'b Chunk) -> Option<Option<u32>> {
        let key = std::ptr::from_ref(list);
        if let Some(&number) = self.blends.numbers.get(&key) {
            return Some(number);
        }
        let number = match self.blend_chunk(list, &[b"spnd"], false)? {
            Some(c) => Some(spnd_id(self.ix, c, &self.p, Reads::Blends)?),
            None => None,
        };
        self.blends.numbers.insert(key, number);
        Some(number)
    }

    /// Looks up blend metadata without taking from the drawing's clipped chunk limit.
    fn blend_chunk(&mut self, list: &'b Chunk, ids: &[&[u8; 4]], nested: bool) -> Option<Option<&'b Chunk>> {
        let clipped = !self.open_clips.is_empty();
        let chunk = find_own(self.ix, list, ids, nested, || !clipped || self.blends.path_budget.take_clipped_chunk());
        if chunk.is_none() {
            push(self.warn, Warning::TooDeep);
        }
        chunk
    }

    /// The links of the link table, read the first time `reads` asks for them. They are checked against
    /// what is left of the chunk limit without taking from it. `None`, with a warning, when the
    /// table has more, or is in a data stream that can't be read or that `reads` has no bytes for.
    fn links(&mut self, reads: Reads) -> Option<&Links> {
        let mut slot = reads as usize;
        if let Some(chunk) = self.links.chunk {
            let data = self.ix.data_for(reads, chunk);
            if data.is_empty() && !chunk.is_empty() {
                return None;
            }
            // The blends take the links that the drawing has read already.
            if let [Some(Some(_)), _] = &self.links.links {
                slot = Reads::Drawing as usize;
            }
            if self.links.links[slot].is_none() {
                let links = links::read(data, &mut self.budget.clone()).ok();
                if links.is_none() {
                    push(self.warn, Warning::TooDeep);
                }
                self.links.links[slot] = Some(links);
            }
        }
        self.links.links[slot].as_ref()?.as_ref()
    }

    /// The links for a blend. Those that only a shadow has read are checked again the first time,
    /// against what is left of the chunk limit then, so that the blend is read as without shadows.
    /// The shadows keep the links when the blend can't have them.
    fn blend_links(&mut self) -> Option<&Links> {
        if self.links.fit_blends.is_none() {
            let fit = match (self.links.chunk, &self.links.links) {
                (Some(chunk), [None | Some(None), Some(Some(_))]) => {
                    links::read(self.ix.data_for(Reads::Blends, chunk), &mut self.budget.clone()).is_ok()
                }
                _ => true,
            };
            if !fit {
                push(self.warn, Warning::TooDeep);
            }
            self.links.fit_blends = Some(fit);
        }
        if self.links.fit_blends == Some(false) {
            return None;
        }
        self.links(Reads::Blends)
    }

    /// Reports the rectangular fallback after artwork, blends and preferences have had their share of the read
    /// limits. Each paragraph's own number is only looked up once, even when multiple clips reuse it.
    fn warn_shaped_paragraph_frames(&mut self) {
        let ix = self.ix;
        let profile = self.p;
        let frames = std::mem::take(&mut self.links.paragraph_frames);
        let mut numbers = frames.into_iter().filter_map(|list| spnd(ix, &profile, list, Reads::Drawing)).peekable();
        // A frame without a readable object number cannot be named by the link table.
        if numbers.peek().is_none() {
            return;
        }
        let shaped = self
            .links(Reads::Drawing)
            .is_some_and(|links| !links.shaped_text_frames.is_empty() && numbers.any(|id| links.shaped_text_frames.contains(&id)));
        if shaped {
            push(self.warn, Warning::UnsupportedObjects);
        }
    }

    /// The first object with `number`, for the texts and paths that the link table names.
    fn linked_object(&mut self, number: u32, reads: Reads) -> Option<LinkedObject<'b>> {
        self.find_linked_objects(reads);
        self.links.objects[reads as usize].as_ref()?.get(&number).copied()
    }

    /// Looks for the texts and paths that the link table names, the first time one is needed and
    /// the table can be read.
    fn find_linked_objects(&mut self, reads: Reads) {
        if self.links.objects[reads as usize].is_none() {
            self.links.objects[reads as usize] = self.linked_objects(reads);
        }
    }

    /// The first object with each of the numbers of the texts and paths that the link table names,
    /// or `None` without its links. The lists of the texts among them go to [`LinkTable::texts`].
    fn linked_objects(&mut self, reads: Reads) -> Option<HashMap<u32, LinkedObject<'b>>> {
        let ix = self.ix;
        let mut out = HashMap::new();
        let links = self.links(reads)?;
        let texts: HashSet<u32> = links.text_paths.keys().copied().collect();
        let paths = links.text_paths.values().copied().chain(links.blends.values().filter_map(|b| b.path));
        let wanted: HashSet<u32> = texts.iter().copied().chain(paths).collect();
        if wanted.is_empty() {
            return Some(out);
        }
        let mut stack: Vec<(&'b Chunk, Option<*const Chunk>, bool)> = ix.root().map(|c| (c, None, false)).into_iter().collect();
        while let Some((list, group, linked)) = stack.pop() {
            if list.is_list(b"obj ") {
                let Some(id) = spnd(ix, &self.p, list, reads).filter(|id| wanted.contains(id)) else { continue };
                let object = out.entry(id).or_insert_with(|| {
                    if texts.contains(&id) {
                        self.links.texts.insert(std::ptr::from_ref(list), id);
                    }
                    LinkedObject { list, group, outside: None }
                });
                if !linked {
                    object.outside.get_or_insert(list);
                }
                continue;
            }
            let clips = list.is_list(b"clpt");
            let (group, linked) = if list.is_list(b"lnkg") { (Some(std::ptr::from_ref(list)), true) } else { (group, linked) };
            stack.extend(ix.children(list).iter().rev().map(|k| (k, if clips { Some(std::ptr::from_ref(k)) } else { group }, linked)));
        }
        Some(out)
    }

    /// Whether objects of type `kind` are shapes, which blends and text can follow.
    fn is_shape(&self, kind: u32) -> bool {
        matches!(kind, RECTANGLE | ELLIPSE | CURVE | POLYGON) || (kind == PATH && self.p.paths)
    }

    /// The path of the object with `number`, read once however many blends follow it. `None` for
    /// one the file does not hold, one in a linked group and one whose shape or place is not read.
    fn blend_path(&mut self, number: u32) -> Option<Arc<BlendPath>> {
        if let Some(path) = self.blends.paths.get(&number) {
            return path.clone();
        }
        let list = self.linked_object(number, Reads::Blends).and_then(|o| o.outside);
        let path = list.and_then(|list| self.path_of(list)).map(Arc::new);
        self.blends.paths.insert(number, path.clone());
        path
    }

    /// The shape and the matrix of object `list`, without the counts of an object read.
    fn path_of(&mut self, list: &'b Chunk) -> Option<BlendPath> {
        let ix = self.ix;
        let data = |c| ix.data_for(Reads::Blends, c);
        let loda = records::loda(data(own_loda(ix, list)?), &self.p, &self.budget.limits, self.warn)?;
        // Another kind would count as an object left out here and again when it is read for itself.
        if !self.is_shape(loda.kind) {
            return None;
        }
        // Before the points, so that a path without a place takes none of their budget.
        let matrix = match own_chunk(ix, list, Own::Trfd.ids()) {
            Some(c) => records::trfd(data(c), &self.p)?,
            // It may have been among the chunks lost.
            None if ix.lost_own(list) => return None,
            None => Matrix::IDENTITY,
        };
        std::mem::swap(self.budget, &mut self.blends.path_budget);
        let geometry = self.shape_of(&loda);
        std::mem::swap(self.budget, &mut self.blends.path_budget);
        Some(BlendPath { geometry: geometry?, matrix })
    }

    /// Adds an object and its nested chains. Completes a blend waiting for this object.
    fn add(&mut self, frame: &mut Frame<'b>, o: Object, mut chains: Vec<LocalChain>) {
        if self.blends.enabled {
            let list = frame.next.checked_sub(1).and_then(|i| frame.chunks.get(i));
            let joins = match (&frame.blend, list) {
                (Some(OpenBlend { second: Some(n), .. }), Some(list)) => self.number(list) == Some(Some(*n)),
                (Some(OpenBlend { second: None, .. }), _) => !frame.skipped,
                _ => false,
            };
            if !joins {
                self.drop_blend(frame);
            }
            let index = frame.objects.len();
            if let Some(OpenBlend { steps, path, .. }) = frame.blend.take() {
                // A path is on the page as it is. Linked groups around the blend would move it.
                let path = path.filter(|_| !frame.around.linked);
                if let Some(chain) =
                    frame.last_chain.and_then(|i| frame.chains.get_mut(i)).filter(|chain| chain.first + chain.steps.len() + 1 == index)
                {
                    chain.steps.push(steps);
                    chain.paths.push(path);
                } else {
                    frame.last_chain = Some(frame.chains.len());
                    frame.chains.push(LocalChain {
                        parents: Vec::new(),
                        first: index - 1,
                        steps: vec![steps],
                        paths: vec![path],
                        shadow: None,
                        extrusion: None,
                    });
                }
            }
            for chain in &mut chains {
                chain.nest(index);
            }
            frame.chains.extend(chains);
            frame.last = list;
            frame.skipped = false;
        }
        frame.objects.push(o);
    }

    /// The `which` chunk object list `list` keeps for itself. In a clipped group it is looked for
    /// once per read, the first time a container's walk needs it, and each chunk the search looks
    /// at counts toward the clipped chunk limit then; past that limit the walk stops (`None`).
    fn own(&mut self, list: &'b Chunk, which: Own) -> Option<Option<&'b Chunk>> {
        let nested = !matches!(which, Own::Flags | Own::Txsm | Own::Bounds);
        if self.open_clips.is_empty() {
            return find_own(self.ix, list, which.ids(), nested, || true);
        }
        let key = (std::ptr::from_ref(list), which);
        if let Some(c) = self.own.get(&key) {
            return Some(*c);
        }
        let Some(c) = find_own(self.ix, list, which.ids(), nested, || self.budget.take_clipped_chunk()) else {
            push(self.warn, Warning::TooDeep);
            self.clip_cut = true;
            return None;
        };
        self.own.insert(key, c);
        Some(c)
    }

    /// The matrix `trfd` holds, or `None` when it can't be read. In a clipped group each `trfd` is
    /// read once per read, however many containers name the group.
    fn trfd(&mut self, c: &'b Chunk) -> Option<Matrix> {
        if self.open_clips.is_empty() {
            return records::trfd(self.ix.data(c), &self.p);
        }
        let ix = self.ix;
        let p = &self.p;
        *self.trfds.entry(std::ptr::from_ref(c)).or_insert_with(|| records::trfd(ix.data(c), p))
    }

    /// What linked group `list` does with its objects (R95), `around` being the matrices of the
    /// linked groups around it and `dropped` [`Ctx::dropped`] before it. `None` when the walk
    /// stops at the clipped chunk limit.
    fn linked(&mut self, list: &'b Chunk, around: Matrix, dropped: usize) -> Option<Linked> {
        let matrix = self.own_matrix(list)?;
        let bounds = if matrix == Matrix::IDENTITY {
            None
        } else {
            self.own(list, Own::Bounds)?.and_then(|c| {
                let mut r = Rd::new(self.ix.data(c));
                let mut corner = || Some(Pt { x: records::coord(&mut r, &self.p)?, y: records::coord(&mut r, &self.p)? });
                let corners = corner().zip(corner());
                if corners.is_none() {
                    push(self.warn, Warning::Damaged);
                    self.misplaced += 1;
                }
                corners.and_then(|(a, b)| Bounds::between(a, b))
            })
        };
        // Each of the box's four sides, and the objects', is rounded to a coordinate unit.
        let nearer = (4.0 * self.p.unit()).max(0.01);
        Some(Linked { matrix, bounds, nearer, around, dropped })
    }

    /// The matrix a group places its objects with. Only a version 3 group has one, in the
    /// transforms argument of its own `lobj` (R33); one that can't be read is damage, and the
    /// group's objects stay where their own transforms put them.
    fn group_placement(&mut self, list: &Chunk) -> Matrix {
        if !self.p.inline_styles {
            return Matrix::IDENTITY;
        }
        let ix = self.ix;
        let Some(arg) =
            own_loda(ix, list).and_then(|c| records::loda(ix.data(c), &self.p, &self.budget.limits, self.warn)).and_then(|l| l.arg(ARG_TRANSFORMS))
        else {
            return Matrix::IDENTITY;
        };
        self.placement(arg)
    }

    /// The matrices of a transforms argument (R33). An envelope among them is not applied: the
    /// shapes keep their outlines, placed by the matrices alone, with the envelopes warning.
    fn placement(&mut self, arg: &[u8]) -> Matrix {
        match inline::transforms(arg, &self.p, &self.budget.limits, self.warn) {
            Some(t) => {
                if t.envelope {
                    push(self.warn, Warning::Envelopes);
                }
                t.matrix
            }
            None => {
                push(self.warn, Warning::Damaged);
                Matrix::IDENTITY
            }
        }
    }

    /// One `LIST obj `: a shape placed by its own transform and then by `outer`, or `None` (a
    /// guideline goes to `guides`). `around` says whether linked groups place it later, and is passed
    /// on to the objects it clips.
    fn object(
        &mut self,
        list: &'b Chunk,
        guides: &mut Vec<Guideline>,
        outer: &Matrix,
        around: Around,
        chains: &mut Vec<LocalChain>,
    ) -> Option<Object> {
        let ix = self.ix;
        let Some(loda) = self.own(list, Own::Loda)?.and_then(|c| records::loda(ix.data(c), &self.p, &self.budget.limits, self.warn)) else {
            push(self.warn, Warning::Damaged);
            self.dropped += 1;
            return None;
        };
        // Guidelines count toward the objects a read maps.
        if !self.budget.take_object() {
            push(self.warn, Warning::TooDeep);
            if loda.kind != GUIDELINE {
                self.dropped += 1;
            }
            return None;
        }
        let flags = self.own(list, Own::Flags)?.and_then(|c| flgs_bytes(ix, c)).map_or(Flags::default(), flag_bits);
        if loda.kind == GUIDELINE {
            guides.extend(loda.arg(ARG_GUIDE).and_then(|b| guideline(b, &self.p)).map(|g| Guideline { hidden: flags.hidden, ..g }));
            return None;
        }
        // Bitmaps are read from version 6 (R79); earlier ones are left out as objects not read.
        if loda.kind == BITMAP
            && let Some(head) = self.p.bmp_head
        {
            return self.image(&loda, list, head, flags);
        }
        if self.p.inline_styles {
            return self.inline_object(&loda, outer, flags);
        }
        let is_text = matches!(loda.kind, text::ARTISTIC | text::PARAGRAPH) && ix.version() >= text::FIRST;
        let geometry = if is_text { None } else { Some(self.geometry(&loda)?) };
        let picture = if is_text { None } else { self.picture_transparency(&loda) };
        let (opacity, mut blend, opacity_mask) = match &picture {
            Some(t) => (1.0, t.blend, None),
            None => self.see_through(&loda, !is_text),
        };
        let nonzero = self.nonzero(&loda);
        let Some(matrix) = self.own_matrix(list) else {
            if is_text {
                self.left_out_text(&loda);
            }
            return None;
        };
        let Some(geometry) = geometry else {
            let (fill_id, outline_id) = self.paint_ids(&loda);
            let fill = fill_id.and_then(|id| self.fill(id));
            // Text counts an outline's dashes for each run (`Ctx::text`).
            let outline = outline_id.and_then(|id| self.text_outline(id));
            let placed = Text { frame: None, matrix, on_path: None, paragraphs: Vec::new(), opacity, blend, flags };
            // Text does not clip: a group its argument 8005 names is left out as objects not read,
            // whether the text is read or not.
            let text = self.text(list, &loda, placed, fill.as_ref(), outline.as_ref(), around.linked);
            if text.is_some() {
                self.left_out_group(&loda);
            }
            return text;
        };
        let (fill_id, outline_id) = self.paint_ids(&loda);
        let (mut fill, mut fountain, mut tiles, mut vector_tiles) = (None, None, None, None);
        match fill_id.map(|id| self.fill_record(id)) {
            Some(Fill::Uniform(c)) => fill = Some(c),
            Some(Fill::Fountain(f)) => fountain = Some(f),
            Some(Fill::Tiles(t)) => tiles = self.tiles(t, &geometry, &matrix, around.linked),
            Some(Fill::VectorTiles(t)) => vector_tiles = self.vector_tiles(t, list, &geometry, &matrix, around.linked),
            Some(Fill::None) | None => {}
        }
        let mut opacity_picture = None;
        if let Some(t) = picture {
            opacity_picture = self.opacity_picture(t, &geometry).map(Box::new);
            if opacity_picture.is_none() {
                push(self.warn, Warning::Lenses);
                blend = Blend::Normal;
            }
        }
        // Past the limit while looking for the fill's matrix, the group around this shape is left
        // out. A group this shape clips would take the cut for its own.
        if self.clip_cut {
            return None;
        }
        let outline = outline_id.and_then(|id| self.outline(id));
        let fountain_ends = fountain.as_deref().and_then(|f| {
            let recorded = loda.arg(ARG_GRADIENT).and_then(|b| recorded_ends(b, &self.p));
            fountain::linear_ends(f, &geometry, &matrix, recorded)
        });
        let arrowheads = match outline_id {
            Some(id) if outline.is_some() && has_ends(&geometry) => self.arrowheads(id),
            _ => Arrowheads::default(),
        };
        let shape = Box::new(Shape {
            geometry,
            matrix,
            fill,
            fountain,
            fountain_ends,
            opacity_mask,
            opacity_picture,
            tiles,
            vector_tiles,
            outline,
            arrowheads,
            nonzero,
            opacity,
            blend,
            flags,
        });
        // A container clips the group its argument 8005 names (R46). An argument too short to name
        // one is damage, and the container has lost what it clips as one whose group is missing
        // has.
        Some(match loda.arg(ARG_CONTAINER) {
            None => Object::Shape(shape),
            Some(b) => match self.id(b) {
                Some(id) => self.clip(shape, id, guides, around, chains),
                None => {
                    self.left_out.emptied_clips += 1;
                    Object::Shape(shape)
                }
            },
        })
    }

    /// The tiles of fill `t` on the shape that `matrix` places `geometry` as (R89). `None` for a
    /// fill whose picture the file does not hold or that can't be read, or whose tiles lie past
    /// what an f64 holds, with a warning, and for a shape without the extent its tiles are sized
    /// by. In a linked group (`linked`) the tiles have no place yet: [`tiles::settle`] gives them
    /// one.
    fn tiles(&mut self, t: TileFill, geometry: &Geometry, matrix: &Matrix, linked: bool) -> Option<Tiles> {
        // Sized before its picture is decoded, which takes from the read's tile bytes.
        let first = self.first_tile(t.size, t.transforms, geometry, matrix, linked)?;
        let (raster, mono) = match t.source {
            TileSource::Pattern { id, foreground, background } => {
                (self.pattern(id).ok()?, Some(Mono { foreground: Some(foreground), background: Some(background) }))
            }
            TileSource::Bitmap(id) => {
                // Some files keep a texture's name and settings without a picture of it.
                if self.bitmap_chunk(id).is_none() {
                    push(self.warn, Warning::UnsupportedFills);
                    return None;
                }
                let raster = self.bitmap(id, self.p.bmp_head?, Budget::take_tile, Warning::UnsupportedFills).ok()?;
                let mono = matches!(raster.pixels, Pixels::Mono(_)).then_some(BLACK_AND_WHITE);
                (raster, mono)
            }
        };
        let matrix = first.map_or(Matrix::IDENTITY, |tile| tiles::place(tile, &raster));
        Some(Tiles { matrix, raster, mono, size: t.size, transforms: t.transforms })
    }

    /// The first tile of a fill, as [`tiles::start`] gives it, or `Some(None)` in a linked group
    /// (`linked`), where it has no place yet. `None` for a fill without tiles.
    fn first_tile(&mut self, size: TileSize, transforms: bool, geometry: &Geometry, matrix: &Matrix, linked: bool) -> Option<Option<[f64; 4]>> {
        if linked {
            // A flat shape shows no tiles wherever linked groups place it. One past what an f64
            // holds, or flat only by rounding, may be brought back.
            return (!tiles::without_extent(size, geometry, matrix)).then_some(None);
        }
        tiles::start(size, transforms, geometry, matrix, self.warn).map(Some)
    }

    /// The tiles of vector pattern `t` on the shape of object `list` that `matrix` places `geometry`
    /// as (R107), given a place and left out as [`Ctx::tiles`] says. A pattern whose drawing holds
    /// nothing paints nothing. `None` too when the walk stops at the clipped chunk limit.
    fn vector_tiles(&mut self, t: VectorFill, list: &'b Chunk, geometry: &Geometry, matrix: &Matrix, linked: bool) -> Option<VectorTiles> {
        let first = self.first_tile(t.size, t.transforms, geometry, matrix, linked)?;
        let found = t.drawings.iter().find_map(|&(id, part)| self.vector_chunk(id).map(|b| (id, b, part)));
        let Some((id, b, part)) = found else {
            push(self.warn, Warning::UnsupportedFills);
            return None;
        };
        // A fill without a part to show or a place takes nothing from the limits.
        let Some(part) = part else {
            push(self.warn, Warning::UnsupportedFills);
            return None;
        };
        let matrix = match first {
            Some(tile) => tiles::fit(tile, part, self.warn)?,
            None => Matrix::IDENTITY,
        };
        let objects = self.vector_drawing(id, b, linked)?;
        // Where a matrix of the fill's own moves the tiles from is not known (R107): they stay as
        // they are without it.
        if self.own(list, Own::FillMatrix)?.is_some_and(|c| !records::is_plain_fill(self.ix.data(c))) {
            push(self.warn, Warning::UnsupportedFills);
        }
        Some(VectorTiles { objects, part, matrix, size: t.size, transforms: t.transforms })
    }

    /// The first `vpat` chunk of pattern `id` (R107).
    fn vector_chunk(&mut self, id: u32) -> Option<&'b [u8]> {
        while !self.vectors.chunks.contains_key(&id) {
            let c = self.vectors.list.next()?;
            if let Some(k) = self.ix.record_id(c) {
                self.vectors.chunks.entry(k).or_insert(c);
            }
        }
        self.vectors.chunks.get(&id).map(|c| self.ix.data(c))
    }

    /// The objects of the drawing in `vpat` chunk `b` of pattern `id`: a `.cmx` file after the id
    /// (R107), read once however many shapes it fills. Its chunks, objects and points count toward
    /// the limits of this read, also those of one that stops at a limit, and the objects it lost
    /// count once in [`Ctx::left_out`]: for a shape in a linked group (`linked`) when
    /// [`tiles::settle`] gives its tiles a place. `None` for one without objects, and, with a
    /// warning, for one that can't be read.
    fn vector_drawing(&mut self, id: u32, b: &[u8], linked: bool) -> Option<Arc<Vec<Object>>> {
        if !self.vectors.read.contains_key(&id) {
            let read = self.read_vector_drawing(b);
            self.vectors.read.insert(id, read);
        }
        let objects = self.vectors.read.get(&id).and_then(|read| read.objects.clone()).filter(|objects| !objects.is_empty());
        match &objects {
            Some(objects) if linked => {
                self.vectors.linked.insert(Arc::as_ptr(objects), id);
            }
            // Without tiles to place, the losses are why the shape shows none.
            _ => self.vectors.count(id, &mut self.left_out),
        }
        objects
    }

    /// The drawing in `vpat` chunk `b`, as [`Ctx::vector_drawing`] says, its losses not counted yet.
    fn read_vector_drawing(&mut self, b: &[u8]) -> VectorDrawing {
        let mut left_out = LeftOut::default();
        let objects = match cmx::pattern(b.get(4..).unwrap_or_default(), self.budget) {
            Ok(d) => {
                left_out = d.left_out;
                for w in d.warnings {
                    push(self.warn, w);
                }
                match d.pages.into_iter().next() {
                    Some(page) => Some(Arc::new(page.layers.into_iter().flat_map(|l| l.objects).collect())),
                    None => {
                        push(self.warn, Warning::Damaged);
                        None
                    }
                }
            }
            Err(e) => {
                push(
                    self.warn,
                    match e {
                        Error::Limit(_) => Warning::TooDeep,
                        Error::Unsupported(_) => Warning::UnsupportedFills,
                        _ => Warning::Damaged,
                    },
                );
                None
            }
        };
        // Points refused here are not those of the next shape.
        self.budget.coordinates_refused();
        VectorDrawing { objects, left_out, counted: false }
    }

    /// The picture of the two-color pattern `id`, decoded once however many shapes it fills; the
    /// fault, with a warning, when it can't be read.
    fn pattern(&mut self, id: u32) -> Result<Arc<Raster>, Fault> {
        if let Some(read) = self.patterns.get(&id) {
            return read.clone();
        }
        while !self.pattern_chunks.contains_key(&id) {
            let Some(c) = self.pattern_list.next() else { break };
            if let Some(k) = self.ix.record_id(c) {
                self.pattern_chunks.entry(k).or_insert(c);
            }
        }
        let read = match self.pattern_chunks.get(&id) {
            None => Err(Fault::Damaged),
            Some(c) => bitmap::read_pattern(self.ix.data(c), |bytes| self.budget.take_tile(bytes) && self.ix.has_room(bytes)).map(Arc::new),
        };
        if let Err(fault) = read {
            self.fault(fault, Warning::UnsupportedFills);
        }
        self.patterns.insert(id, read.clone());
        read
    }

    /// The warning of a bitmap or an arrowhead that can't be read: `unsupported` for a bitmap of a
    /// model not read.
    fn fault(&mut self, fault: Fault, unsupported: Warning) {
        push(
            self.warn,
            match fault {
                Fault::Damaged => Warning::Damaged,
                Fault::Unsupported => unsupported,
                Fault::Limit => Warning::TooDeep,
            },
        );
    }

    /// An object's fill and outline.
    fn paint(&mut self, loda: &Loda) -> (Option<Color>, Option<Outline>) {
        let (fill_id, outline_id) = self.paint_ids(loda);
        let fill = fill_id.and_then(|id| self.fill(id));
        let outline = outline_id.and_then(|id| self.outline(id));
        (fill, outline)
    }

    /// The record ids of an object's fill and outline. Without a fill or outline argument of its
    /// own, an object takes its style's (R45). The style id is a u16 in files of 16-bit fields.
    fn paint_ids(&mut self, loda: &Loda) -> (Option<u32>, Option<u32>) {
        let style = loda.arg(ARG_STYLE).and_then(|b| if self.p.short { self.short_id(b) } else { self.id(b) });
        let fill_id = match loda.arg(ARG_FILL) {
            Some(b) => self.id(b),
            None => style.and_then(|s| self.style_entry(s, Styles::fill)),
        };
        let outline_id = match loda.arg(ARG_OUTLINE) {
            Some(b) => self.id(b),
            None => style.and_then(|s| self.style_entry(s, Styles::outline)),
        };
        (fill_id, outline_id)
    }

    /// An object's opacity, blend mode and opacity mask. A uniform transparency from version 7
    /// applies (R47). A linear graded one of versions 13 to 15 whose fill is a grayscale fountain
    /// gives a mask (R103) on a `shape`; text and bitmaps take none. A lens, a transparency made of
    /// another kind of fill (R69), and one of an earlier version, is not applied: the object shows
    /// opaque.
    fn see_through(&mut self, loda: &Loda, shape: bool) -> (f32, Blend, Option<Arc<OpacityMask>>) {
        let Some(b) = loda.arg(ARG_LENS) else { return (1.0, Blend::Normal, None) };
        if records::picture_transparency_body(b, &self.p).is_some() {
            push(self.warn, Warning::Lenses);
            return (1.0, Blend::Normal, None);
        }
        let read = records::transparency(b, &self.p);
        if let Some(t) = read
            && let Some(ends) = t.mask_ends
        {
            if shape
                && let Fill::Fountain(fill) = self.fill_record(t.fill)
                && fill.kind == FountainKind::Linear
                && fill.stops.iter().all(|s| matches!(s.color, Color::Gray(_)))
            {
                return (1.0, t.blend, Some(Arc::new(OpacityMask { fill, ends })));
            }
            push(self.warn, Warning::Lenses);
            return (1.0, Blend::Normal, None);
        }
        // The fill it is made of; `None` for one that is missing.
        let fill = read.and_then(|t| self.fill_kind(t.fill));
        match read {
            // A fill of a type past uniform varies over the object.
            Some(t) if fill.and_then(|f| f.kind).is_none_or(|k| k <= 1) => {
                // A fill that is missing or can't be read is damage; id 0 without a record is no
                // fill. The transparency reads as uniform.
                if fill.map_or(t.fill != 0, |f| f.damaged) {
                    push(self.warn, Warning::Damaged);
                }
                (t.opacity, t.blend, None)
            }
            _ => {
                push(self.warn, Warning::Lenses);
                (1.0, Blend::Normal, None)
            }
        }
    }

    /// The transparency of an object that a picture grades (R117), in a read that gives effects.
    /// `None` for another transparency.
    fn picture_transparency(&self, loda: &Loda) -> Option<records::PictureTransparency> {
        loda.arg(ARG_LENS).filter(|_| self.blends.effects).and_then(|b| records::picture_transparency(b, &self.p))
    }

    /// The picture of transparency `t` on a shape of `geometry` (R117). `None` for a fill without a
    /// picture in grays that the file holds.
    fn opacity_picture(&mut self, t: records::PictureTransparency, geometry: &Geometry) -> Option<OpacityPicture> {
        if self.fill_kind(t.fill)?.kind != Some(records::COLOR_BITMAP) {
            return None;
        }
        let Fill::Tiles(fill) = self.fill_record(t.fill) else { return None };
        let TileSource::Bitmap(id) = fill.source else { return None };
        // Checked before the picture takes from the read's tile bytes.
        if !bitmap::is_gray(self.bitmap_chunk(id)?, self.p.bmp_head?) {
            return None;
        }
        // The picture lies on the shape's own box, and the shape's matrix places both.
        let Tiles { raster, matrix, .. } = self.tiles(TileFill { transforms: false, ..fill }, geometry, &Matrix::IDENTITY, false)?;
        Some(OpacityPicture { raster, matrix, black: t.black, white: t.white })
    }

    /// What fill record `id` is to a transparency, found the first time one names it; `None` for a
    /// record that is missing.
    fn fill_kind(&mut self, id: u32) -> Option<records::FillKind> {
        let f = self.fill_chunks.get_mut(&id)?;
        Some(*f.kind.get_or_insert_with(|| records::fill_kind(self.ix.data(f.chunk), &self.p)))
    }

    /// The transform an object keeps in its `trfd` (R8). One that is there but can't be read is
    /// damage; the object stays where it is. `None` when the search for it stopped at the clipped
    /// chunk limit.
    fn own_matrix(&mut self, list: &'b Chunk) -> Option<Matrix> {
        Some(match self.own(list, Own::Trfd)? {
            None => Matrix::IDENTITY,
            Some(c) => self.trfd(c).unwrap_or_else(|| {
                push(self.warn, Warning::Damaged);
                self.misplaced += 1;
                Matrix::IDENTITY
            }),
        })
    }

    /// The group that argument 8005 of `loda`, an object that does not clip (a bitmap or text,
    /// read or left out), names is left out as objects not read, and the object counts as a
    /// container that lost what it clips. A group that is missing, or past the depth limit, counts
    /// too; one that holds no
    /// objects loses nothing, and one that holds only guidelines does not count but gives the
    /// warning, since they are not read.
    fn left_out_group(&mut self, loda: &Loda) {
        if let Some(b) = loda.arg(ARG_CONTAINER) {
            let (objects, guidelines) = self.id(b).map_or((true, false), |id| self.clip_holds_objects(id));
            if objects || guidelines {
                push(self.warn, Warning::UnsupportedObjects);
            }
            if objects {
                self.left_out.emptied_clips += 1;
            }
        }
    }

    /// A bitmap object (R79): the bitmap that its argument 30 names, in the box from its first
    /// corner (the bitmap's top left) to its second (the bottom right), then placed by its own
    /// transform. An argument that is missing or short, an empty box, or a bitmap that isn't
    /// there or can't be read is damage; a bitmap of a model not read or past the bitmap limits
    /// is left out with that warning. `head` is where the `bmp ` chunk's header lies after its
    /// image id (R78). Each object left out counts as an object not mapped and as a bitmap left
    /// out, whether its bitmap is damaged, of a model not read or past the bitmap limits.
    fn image(&mut self, loda: &Loda, list: &'b Chunk, head: usize, flags: Flags) -> Option<Object> {
        let image = self.read_image(loda, list, head, flags);
        if image.is_none() {
            // Whatever the reason, the bitmap object is left out and not mapped: a container that
            // clips only it has lost what it clips.
            self.left_out.bitmaps += 1;
            self.dropped += 1;
            self.left_out_group(loda);
        }
        image
    }

    /// [`Ctx::image`] without the counts of the object left out, which `image` makes for every
    /// `None`.
    fn read_image(&mut self, loda: &Loda, list: &'b Chunk, head: usize, flags: Flags) -> Option<Object> {
        let place = loda.arg(ARG_COORDS).and_then(|b| {
            let mut r = Rd::new(b);
            let corners = [
                records::coord(&mut r, &self.p)?,
                records::coord(&mut r, &self.p)?,
                records::coord(&mut r, &self.p)?,
                records::coord(&mut r, &self.p)?,
            ];
            Some((corners, Rd::at(b, BITMAP_ID_AT).u32()?, b))
        });
        let Some(([x1, y1, x2, y2], id, coords)) = place.filter(|([x1, y1, x2, y2], _, _)| x1 != x2 && y1 != y2) else {
            push(self.warn, Warning::Damaged);
            return None;
        };
        let raster = match self.bitmap(id, head, Budget::take_bitmap, Warning::UnsupportedObjects) {
            Ok(raster) => raster,
            Err(_) => return None,
        };
        let (w, h) = (f64::from(raster.width), f64::from(raster.height));
        let fit = Matrix([(x2 - x1) / w, 0.0, 0.0, (y2 - y1) / h, x1, y1]);
        let (opacity, blend, _) = self.see_through(loda, false);
        let matrix = self.own_matrix(list)?.after(&fit);
        let clip = if self.ix.version() >= 900 { bitmap_clip(coords, [x1, y1, x2, y2], (w, h), &self.p, self.budget, self.warn) } else { None };
        let (fill, outline) = self.paint(loda);
        // A bitmap does not clip: a group its argument 8005 names is left out as objects not read.
        self.left_out_group(loda);
        // A 1-bit bitmap's black pixels take the outline's color and its white pixels the fill
        // (R79). Black and white are the defaults only when the object carries no fill, no
        // outline and no style; otherwise a paint it resolves to none of leaves those pixels clear.
        let mono = matches!(raster.pixels, Pixels::Mono(_)).then(|| {
            if [ARG_FILL, ARG_OUTLINE, ARG_STYLE].iter().any(|&a| loda.arg(a).is_some()) {
                Mono { foreground: outline.as_ref().map(|o| o.color.clone()), background: fill.clone() }
            } else {
                BLACK_AND_WHITE
            }
        });
        Some(Object::Image(Box::new(Image { raster, matrix, clip, fill, outline, mono, opacity, blend, flags })))
    }

    /// The bitmap of image `id`, decoded once however many objects show it; the fault, with a
    /// warning, when it can't be read: `unsupported` for a bitmap of a model not read. A bitmap
    /// that isn't there is damage. `take` takes the bytes of an object's bitmap or of a fill's
    /// picture: one refused to a fill may still fit an object, and the other way around.
    fn bitmap(&mut self, id: u32, head: usize, take: fn(&mut Budget, usize) -> bool, unsupported: Warning) -> Result<Arc<Raster>, Fault> {
        if let Some(read) = self.bitmaps.get(&id).cloned() {
            // An object and a fill that name one bitmap each give their own warning.
            if let Err(fault) = read {
                self.fault(fault, unsupported);
            }
            return read;
        }
        let read = match self.bitmap_chunk(id) {
            None => Err(Fault::Damaged),
            Some(b) => bitmap::read(b, head, |bytes| take(self.budget, bytes) && self.ix.has_room(bytes)).map(|read| {
                if read.damaged {
                    push(self.warn, Warning::Damaged);
                }
                Arc::new(read.raster)
            }),
        };
        if let Err(fault) = read {
            self.fault(fault, unsupported);
        }
        if !matches!(read, Err(Fault::Limit)) {
            self.bitmaps.insert(id, read.clone());
        }
        read
    }

    /// The first `bmp ` chunk of image `id`: one already looked at, or the next in file order
    /// whose id it is, the ids of those passed on the way kept.
    fn bitmap_chunk(&mut self, id: u32) -> Option<&'b [u8]> {
        if let Some(c) = self.bitmap_chunks.get(&id) {
            return Some(self.ix.data(c));
        }
        while let Some(&c) = self.bitmap_list.get(self.bitmap_next) {
            self.bitmap_next += 1;
            if let Some(k) = self.ix.record_id(c) {
                let first = *self.bitmap_chunks.entry(k).or_insert(c);
                if k == id {
                    return Some(self.ix.data(first));
                }
            }
        }
        None
    }

    /// Whether `objects` draw nothing: none at all, or only text without characters, bitmaps that
    /// show none of their pixels ([`Ctx::all_clear`]), and groups of these.
    fn draw_nothing(&mut self, objects: &[Object]) -> bool {
        let mut stack = vec![objects];
        while let Some(objects) = stack.pop() {
            for o in objects {
                match o {
                    Object::Text(t) if t.paragraphs.iter().flat_map(|p| &p.runs).all(|r| r.text.is_empty()) => {}
                    Object::Image(i) if self.all_clear(i) => {}
                    Object::Group { objects, .. } => stack.push(objects),
                    _ => return false,
                }
            }
        }
        true
    }

    /// Whether `image` is a bitmap whose crop shows none of it, or a 1-bit bitmap whose pixels are
    /// all clear: each is of a color the object has none of, or its mask leaves it clear.
    fn all_clear(&mut self, image: &Image) -> bool {
        if image.clip.as_ref().is_some_and(|clip| clip.subpaths.is_empty()) {
            return true;
        }
        let Some(mono) = &image.mono else { return false };
        // These need no look at the pixels.
        match (&mono.foreground, &mono.background) {
            (None, None) => return true,
            (Some(_), Some(_)) if image.raster.alpha.is_none() => return false,
            _ => {}
        }
        let (black, white) = *self.mono_shown.entry(Arc::as_ptr(&image.raster)).or_insert_with(|| bitmap::mono_shown(&image.raster));
        (!black || mono.foreground.is_none()) && (!white || mono.background.is_none())
    }

    /// `container` and the objects of the clipped group `id`, which keep their own transforms.
    /// A group that isn't there is damage; one already being read, past the depth limit or past
    /// the chunks clipped groups may walk is left out with the limit warning, the guidelines it
    /// holds included. Either way the container stays, as a plain shape, and counts as a container
    /// that lost what it clips; so does one whose clipped group's objects were all left out, a group
    /// past the depth limit among them, whose unread contents count as left out, as do the objects
    /// lost while the file was indexed. A container left with only objects that draw nothing
    /// ([`Ctx::draw_nothing`]) counts too when others were left out, and keeps them. The objects of a
    /// group left out at a limit count only with that container.
    fn clip(&mut self, container: Box<Shape>, id: u32, guides: &mut Vec<Guideline>, around: Around, chains: &mut Vec<LocalChain>) -> Object {
        let Some(&group) = self.clips.get(&id) else {
            push(self.warn, Warning::Damaged);
            self.left_out.emptied_clips += 1;
            return Object::Shape(container);
        };
        if self.open_clips.contains(&id) || self.open_clips.len() >= MAX_CLIP_DEPTH {
            push(self.warn, Warning::TooDeep);
            self.left_out.emptied_clips += 1;
            return Object::Shape(container);
        }
        self.open_clips.push(id);
        let (ix, mark, counted, dropped, misplaced) = (self.ix, guides.len(), self.left_out, self.dropped, self.misplaced);
        let patterns = self.vectors.counted.len();
        let paragraph_checkpoint = self.links.paragraph_frames.len();
        let (objects, mut clipped_chains) = self.objects(group, guides, around);
        self.misplaced = misplaced;
        self.open_clips.pop();
        if std::mem::take(&mut self.clip_cut) {
            guides.truncate(mark);
            self.links.discard_paragraph_frames(paragraph_checkpoint);
            self.left_out = LeftOut { emptied_clips: counted.emptied_clips + 1, ..counted };
            // The losses of the patterns first shown in the group count with the next shape that
            // shows them.
            for id in self.vectors.counted.split_off(patterns) {
                if let Some(read) = self.vectors.read.get_mut(&id) {
                    read.counted = false;
                }
            }
            return Object::Shape(container);
        }
        // The clipped group's own flags hide or lock the objects it holds; it and the container
        // hide its guidelines.
        let flags = state(ix, group);
        hide_guides(guides, mark, flags);
        hide_guides(guides, mark, container.flags);
        if ix.lost_objects(group) {
            self.dropped += 1;
        }
        if self.dropped > dropped && self.draw_nothing(&objects) {
            self.left_out.emptied_clips += 1;
        }
        if objects.is_empty() {
            return Object::Shape(container);
        }
        let mut objects = objects;
        for o in &mut objects {
            inherit(o, flags);
        }
        for chain in &mut clipped_chains {
            chain.inherit(flags);
        }
        chains.extend(clipped_chains);
        Object::Clip { container, objects }
    }

    /// A text object of version 7 or later, placed as `placed` says, from the `txsm` chunk its list
    /// holds (R81). Its characters take `fill` and `outline`, the object's, unless their style
    /// names others. A list without a `txsm` chunk, such as a later frame of paragraph text that
    /// flows from frame to frame, is left out as not read; one whose chunk doesn't parse, or a
    /// paragraph text without its frame, is damage. Past the paragraphs, characters and character
    /// styles a read takes, counted before they are read, the text is left out. Text set along a
    /// path names it ([`Ctx::text_path`]); where the path isn't found or read it is straight text,
    /// with the unsupported-objects warning. Characters that a style turns or shifts are read in
    /// place, with that warning too. `linked` says whether linked groups place the text later.
    fn text(
        &mut self,
        list: &'b Chunk,
        loda: &Loda,
        placed: Text,
        fill: Option<&Color>,
        outline: Option<&Rc<Outline>>,
        linked: bool,
    ) -> Option<Object> {
        let text = self.read_text(list, loda, placed, fill, outline, linked);
        if text.is_none() {
            self.left_out_text(loda);
        }
        text
    }

    /// A text object that is left out, for whatever reason: counted as text left out and as an
    /// object not mapped, so that a container that clips only it has lost what it clips. A group
    /// its argument 8005 names is left out too, and counts as [`Ctx::left_out_group`] says, as it
    /// does for a text that is read.
    fn left_out_text(&mut self, loda: &Loda) {
        self.left_out.text += 1;
        self.dropped += 1;
        self.left_out_group(loda);
    }

    /// [`Ctx::text`] without the counts of the object left out, which `text` makes for every
    /// `None`.
    fn read_text(
        &mut self,
        list: &'b Chunk,
        loda: &Loda,
        placed: Text,
        fill: Option<&Color>,
        outline: Option<&Rc<Outline>>,
        linked: bool,
    ) -> Option<Object> {
        let Some(c) = self.own(list, Own::Txsm)? else {
            push(self.warn, Warning::UnsupportedObjects);
            return None;
        };
        // The frame is checked before the characters are read, so that a paragraph text without
        // one is not read at all.
        let frame = if loda.kind == text::PARAGRAPH {
            let Some(f) = loda.arg(ARG_COORDS).and_then(|b| self.frame(b)) else {
                push(self.warn, Warning::Damaged);
                return None;
            };
            Some(f)
        } else {
            None
        };
        self.read_fonts();
        let t = match self.txsm(c) {
            Ok(t) => t,
            Err(text::Refused::Damaged) => {
                push(self.warn, Warning::Damaged);
                return None;
            }
            Err(text::Refused::Limit) => {
                push(self.warn, Warning::TooDeep);
                return None;
            }
            Err(text::Refused::Unsupported) => {
                push(self.warn, Warning::UnsupportedObjects);
                return None;
            }
        };
        if !self.budget.take_text(t.taken) {
            push(self.warn, Warning::TooDeep);
            return None;
        }
        if t.frame_unread {
            push(self.warn, Warning::UnsupportedObjects);
        }
        if frame.is_some() && self.links.chunk.is_some() && self.links.seen_paragraph_frames.insert(std::ptr::from_ref(list)) {
            self.links.paragraph_frames.push(list);
        }
        let mut paragraphs: Vec<Paragraph> = t.paras.iter().map(|p| self.paragraph(p, fill, outline)).collect();
        paragraphs.extend(t.styled.iter().map(|p| self.styled_paragraph(p, fill, outline)));
        let on_path = if t.on_path { self.text_path(list, t.along, &paragraphs, linked) } else { None };
        let mut text = Text { frame, on_path, paragraphs, ..placed };
        unstretch(&mut text);
        Some(Object::Text(Box::new(text)))
    }

    /// The path that text object `list` is set along, `along` being what its `txsm` chunk says of
    /// its place there (R114). `None`, with the unsupported-objects warning, when the chunk doesn't
    /// say, no path is linked to it (R115), the path can't be read, or a linked or clipped group
    /// holds only one of the two, and when no text can run along the path. With `linked`, linked
    /// groups place the path later, and [`settle_paths`] checks the last of these then. The warning
    /// alone is given for what no sample file shows: fields of unknown meaning with other values, a
    /// path of a kind whose start is not known, and paragraphs centered, aligned right or justified.
    fn text_path(&mut self, list: &'b Chunk, along: Option<text::Along>, paragraphs: &[Paragraph], linked: bool) -> Option<TextPath> {
        let line = along.and_then(|along| Some((along, self.linked_line(list)?)));
        let found = line.filter(|(_, line)| linked || line.carries);
        let known = |(along, line): &(text::Along, TextLine)| {
            along.plain && line.known && paragraphs.iter().all(|p| matches!(p.align, Align::None | Align::Left))
        };
        if !found.as_ref().is_some_and(known) {
            push(self.warn, Warning::UnsupportedObjects);
        }
        let (along, line) = found?;
        Some(TextPath { geometry: line.geometry, matrix: line.matrix, offset: along.offset, distance: along.distance, centered: line.closed })
    }

    /// The path the link table pairs with text object `list` (R115). Each path is read once.
    fn linked_line(&mut self, list: &'b Chunk) -> Option<TextLine> {
        self.find_linked_objects(Reads::Drawing);
        let text = *self.links.texts.get(&std::ptr::from_ref(list))?;
        let path = *self.links(Reads::Drawing)?.text_paths.get(&text)?;
        let (text, line) = (self.linked_object(text, Reads::Drawing)?, self.linked_object(path, Reads::Drawing)?);
        if text.group != line.group {
            return None;
        }
        if let Some(line) = self.links.text_lines.get(&path) {
            return line.clone();
        }
        let line = self.text_line(line.list);
        if let Some(line) = &line {
            self.links.own_places.insert(Arc::as_ptr(&line.geometry), (line.matrix, line.carries));
        }
        self.links.text_lines.insert(path, line.clone());
        line
    }

    /// The shape of object `list` as a path for text, or `None` for an object that is not a shape,
    /// can't be read, or has a matrix that places everything at one point or is not finite.
    fn text_line(&mut self, list: &'b Chunk) -> Option<TextLine> {
        let ix = self.ix;
        let loda = own_loda(ix, list).and_then(|c| records::loda(ix.data(c), &self.p, &self.budget.limits, self.warn))?;
        if !self.is_shape(loda.kind) {
            return None;
        }
        let matrix = match own_chunk(ix, list, Own::Trfd.ids()) {
            Some(c) => records::trfd(ix.data(c), &self.p)?,
            // It may have been among the chunks lost.
            None if ix.lost_own(list) => return None,
            None => Matrix::IDENTITY,
        };
        let [a, b, c, d, ..] = matrix.0;
        if [a, b, c, d] == [0.0; 4] || !matrix.0.into_iter().all(f64::is_finite) {
            return None;
        }
        self.budget.swap_text_paths();
        // An ellipse, arc, or rounded rectangle is at most a few curves.
        let fits = !matches!(loda.kind, ELLIPSE | RECTANGLE) || self.budget.take_coordinates(13);
        let shape = if fits { self.shape_of(&loda) } else { None };
        self.budget.swap_text_paths();
        if !fits {
            push(self.warn, Warning::TooDeep);
        }
        let (geometry, closed, known) = match shape? {
            Geometry::Ellipse { .. } => {
                let path = loda.arg(ARG_COORDS).and_then(|b| geometry::whole_ellipse(b, &self.p))?;
                (Geometry::Path(path), true, true)
            }
            Geometry::Path(path) => {
                // A path without a line has no place for text.
                let closed = path.subpaths.first().filter(|s| !s.segments.is_empty())?.closed;
                let known = path.subpaths.len() == 1 && matches!(loda.kind, CURVE | PATH);
                (Geometry::Path(path), closed, known)
            }
            rect @ Geometry::Rect { .. } => (rect, true, false),
        };
        let carries = tiles::carries_text(&geometry, &matrix);
        Some(TextLine { geometry: Arc::new(geometry), matrix, closed, known, carries })
    }

    /// The `font` records of the drawing (R85), read the first time a text object is: a record
    /// that doesn't parse is damage, and the text that names it has no font.
    fn read_fonts(&mut self) {
        let version = self.ix.version();
        for c in std::mem::take(&mut self.font_chunks) {
            match text::font_name(self.ix.data(c), version, records::MAX_NAME) {
                Some((id, charset, name)) => {
                    // A name before version 12 in a multibyte set reads its bytes from 0x80 as
                    // Windows-1252 (see `text::byte_char`).
                    if version < 1200 && text::multibyte(charset) && !name.is_ascii() {
                        push(self.warn, Warning::UnsupportedObjects);
                    }
                    let name: Arc<str> = name.into();
                    self.font_ids.entry(id).or_insert_with(|| name.clone());
                    self.font_names.entry((id, charset)).or_insert(name);
                }
                None => push(self.warn, Warning::Damaged),
            }
        }
    }

    /// The `txsm` chunk `c` (R81), against the paragraphs, characters and character styles the read
    /// may still take. A refused chunk is parsed once in a read, and later objects that name it are
    /// refused the same way. A chunk that parses inside a clipped group is kept, up to
    /// MAX_TEXT_KEPT, so the other containers that name the group get the same text without
    /// parsing it again; it is parsed again past that limit, outside a clipped group, or when the
    /// kept text no longer fits what the read may take. Every object that keeps the text still
    /// takes its paragraphs, characters and styles from the read. What the read may take only goes
    /// down, so a chunk past it stays past it. A chunk that is parsed again without being kept has
    /// its frames, which a parse passes over freely, charged to the text limit first, when they
    /// and its text fit; when they do not it is refused at the limit, with nothing charged. So
    /// parsing text that is not kept, over and over, is bounded by the text limit even when the
    /// text holds no paragraphs.
    fn txsm(&mut self, c: &'b Chunk) -> Result<Rc<text::Txsm>, text::Refused> {
        // Text kept from an earlier object that no longer fits what the read may take is parsed
        // again, since another layout of the chunk may still fit.
        if let Some(t) = self.texts.get(&std::ptr::from_ref(c))
            && t.as_ref().map_or(true, |t| t.taken <= self.budget.text_left())
        {
            return t.clone();
        }
        if let Some(Ok(old)) = self.texts.remove(&std::ptr::from_ref(c)) {
            self.texts_kept = self.texts_kept.saturating_sub(old.taken.max(1));
        }
        if let Some(&(frames, taken)) = self.texts_unkept.get(&std::ptr::from_ref(c)) {
            if !frames.checked_add(taken).is_some_and(|n| n <= self.budget.text_left()) {
                self.texts.insert(std::ptr::from_ref(c), Err(text::Refused::Limit));
                return Err(text::Refused::Limit);
            }
            self.budget.take_text(frames);
        }
        #[cfg(test)]
        TEXTS_PARSED.with(|count| count.set(count.get().saturating_add(1)));
        let (t, refused) = text::read(self.ix.data(c), self.ix.version(), self.budget.text_left());
        self.budget.take_text(refused);
        let t = t.map(Rc::new);
        // Text that parses is kept only inside a clipped group, the one way an object is read
        // again, and only up to MAX_TEXT_KEPT entries, each text counting at least one; elsewhere
        // it is freed once the object is built.
        match &t {
            Err(_) => {
                self.texts.insert(std::ptr::from_ref(c), t.clone());
            }
            Ok(kept) if !self.open_clips.is_empty() && self.texts_kept.saturating_add(kept.taken.max(1)) <= MAX_TEXT_KEPT => {
                self.texts_kept += kept.taken.max(1);
                self.texts_unkept.remove(&std::ptr::from_ref(c));
                self.texts.insert(std::ptr::from_ref(c), t.clone());
            }
            Ok(unkept) => {
                self.texts_unkept.insert(std::ptr::from_ref(c), (unkept.frames, unkept.taken));
            }
        }
        t
    }

    /// A paragraph text's frame (R6, R81): 4 bytes, then its width and height. A side that is not
    /// above 0 gives none.
    fn frame(&self, b: &[u8]) -> Option<(f64, f64)> {
        let mut r = Rd::at(b, 4);
        let (w, h) = (records::coord(&mut r, &self.p)?, records::coord(&mut r, &self.p)?);
        (w > 0.0 && h > 0.0).then_some((w, h))
    }

    /// A paragraph's runs: each character takes the look its paragraph's style gives its script (R84)
    /// with what its character style sets over it (R82). Characters that look the same, side by side,
    /// form one run; a carriage return becomes a line break. A character that names a character
    /// style the paragraph doesn't have takes the first entry of the list, the paragraph's own
    /// (R82), and is damage.
    fn paragraph(&mut self, p: &text::Para, fill: Option<&Color>, outline: Option<&Rc<Outline>>) -> Paragraph {
        let mut eq = std::mem::take(&mut self.outline_eq);
        let paragraph = self.paragraph_with(p, fill, outline, |a, b| same_look(a, b, &mut eq));
        self.outline_eq = eq;
        paragraph
    }

    /// Builds a paragraph using `equal` to compare each newly resolved look with earlier looks.
    /// Nonzero indents from the paragraph's style, and its tab, bullet, hyphenation or drop cap
    /// entries (R84), are left out with a warning.
    fn paragraph_with(
        &mut self,
        p: &text::Para,
        fill: Option<&Color>,
        outline: Option<&Rc<Outline>>,
        mut equal: impl FnMut(&Look, &Look) -> bool,
    ) -> Paragraph {
        let (base, align) = match &self.styles {
            Ok(s) => {
                if s.indented(p.style) || s.decorated(p.style) {
                    push(self.warn, Warning::UnsupportedObjects);
                }
                (s.fonts(p.style), s.align(p.style))
            }
            Err(()) => {
                push(self.warn, Warning::Damaged);
                (None, None)
            }
        };
        let align = match align {
            Some(1) => Align::Left,
            Some(2) => Align::Center,
            Some(3) => Align::Right,
            Some(4) => Align::Justify,
            Some(5) => Align::ForceJustify,
            _ => Align::None,
        };
        // Most text needs no second list of its characters.
        if script::all_latin(&p.chars) {
            let runs = self.runs(&p.chars, p.styles.len(), &mut equal, |cx, at| cx.look(p.styles.get(at), base, Script::Latin, fill, outline));
            return Paragraph { align, line_spacing: None, runs };
        }
        if p.chars.iter().any(|&(at, _)| at >= p.styles.len()) {
            push(self.warn, Warning::Damaged);
        }
        // Each character style gives a look for each script, and a paragraph without any its own.
        let faces = Script::ALL.len();
        let charset = |at: usize| byte_set(p.styles.get(at), base);
        let in_set = |at: usize, script: Script| base.is_none_or(|b| b[script as usize].charset == charset(at));
        let chars = script::by_face(&p.chars, p.styles.len(), charset, in_set);
        let runs = self.runs(&chars, p.styles.len().max(1).saturating_mul(faces), &mut equal, |cx, at| {
            cx.look(p.styles.get(at / faces), base, Script::ALL[at % faces], fill, outline)
        });
        Paragraph { align, line_spacing: None, runs }
    }

    /// Reads a paragraph of version 16 or later text (R108 to R112). Each character uses its script's
    /// face from its style entry. An invalid entry uses entry 0 and gives a damage warning.
    /// Unsupported style settings give the unsupported-objects warning.
    fn styled_paragraph(&mut self, p: &text16::Para, fill: Option<&Color>, outline: Option<&Rc<Outline>>) -> Paragraph {
        let mut eq = std::mem::take(&mut self.outline_eq);
        if p.unread {
            push(self.warn, Warning::UnsupportedObjects);
        }
        let align = match p.align {
            Some(1) => Align::Left,
            Some(2) => Align::Center,
            Some(3) => Align::Right,
            Some(4) => Align::Justify,
            Some(5) => Align::ForceJustify,
            _ => Align::None,
        };
        if p.chars.iter().any(|&(at, _)| at >= p.looks.len()) {
            push(self.warn, Warning::Damaged);
        }
        // Each entry gives a look for each script.
        let faces = Script::ALL.len();
        let chars = script::by_face(&p.chars, p.looks.len(), |at| p.looks.get(at).map_or(0, |l| l.charset), |_, _| true);
        let runs = self.runs(&chars, p.looks.len().saturating_mul(faces), &mut |a: &Look, b: &Look| same_look(a, b, &mut eq), |cx, at| {
            let look = &p.looks[at / faces];
            cx.styled_look(look, &look.faces[at % faces], fill, outline)
        });
        self.outline_eq = eq;
        if p.chars.iter().any(|(_, u)| matches!(u, text::Unit::Byte(b'\t') | text::Unit::Wide(9))) {
            push(self.warn, Warning::UnsupportedObjects);
        }
        Paragraph { align, line_spacing: p.line_spacing, runs }
    }

    /// The look for one script in a style entry of version 16 or later (R110, R111).
    fn styled_look(&mut self, l: &text16::Look, face: &text16::Face, fill: Option<&Color>, outline: Option<&Rc<Outline>>) -> (Look, u16) {
        use text16::Paint;
        if l.moved || l.dashed || l.inexact_color || face.decorated || face.unsure {
            push(self.warn, Warning::UnsupportedObjects);
        }
        if l.unknown_color {
            push(self.warn, Warning::UnknownColors);
        }
        let font = face.font.as_ref().map(|name| match self.json_fonts.get(name.as_str()) {
            Some(shared) => shared.clone(),
            None => {
                let shared: Arc<str> = name.as_str().into();
                self.json_fonts.insert(name.clone(), shared.clone());
                shared
            }
        });
        let fill = match &l.fill {
            Paint::Inherit => fill.cloned(),
            Paint::Clear => None,
            Paint::Set(c) => Some(c.clone()),
            Paint::Unread => {
                push(self.warn, Warning::UnsupportedFills);
                None
            }
        };
        let outline = match &l.outline {
            Paint::Inherit => outline.cloned(),
            Paint::Clear | Paint::Unread => None,
            Paint::Set(o) => Some(Rc::new(o.clone())),
        };
        (Look { font, size: face.size, weight: face.weight, italic: face.italic, fill, outline }, l.charset)
    }

    /// The runs of `chars`, each with the number of its style among `count` styles: `resolve` gives
    /// the look and character set of a style, found once. Characters that look the same, side by
    /// side, form one run; a carriage return becomes a line break. A character that names a style
    /// past `count` takes style 0, and is damage.
    fn runs(
        &mut self,
        chars: &[(usize, text::Unit)],
        count: usize,
        equal: &mut dyn FnMut(&Look, &Look) -> bool,
        mut resolve: impl FnMut(&mut Self, usize) -> (Look, u16),
    ) -> Vec<Run> {
        // Each used character style's look, character set and canonical look number, found once.
        let mut looks: HashMap<usize, (Look, u16, usize)> = HashMap::new();
        // The first character style resolved for each distinct look, in resolution order.
        let mut canonical: Vec<usize> = Vec::new();
        let mut runs: Vec<Run> = Vec::new();
        let mut source: Option<Rc<Outline>> = None;
        let mut units: Vec<u16> = Vec::new();
        let mut last: Option<usize> = None;
        for &(at, unit) in chars {
            let at = if at < count {
                at
            } else {
                push(self.warn, Warning::Damaged);
                0
            };
            let charset = match looks.get(&at) {
                Some((_, charset, _)) => *charset,
                None => {
                    let look = resolve(self, at);
                    let charset = look.1;
                    // Only the first distinct looks are searched: past them a new look takes its
                    // own number, so a paragraph of many styles costs a bounded scan for each.
                    // `flush` still joins runs of equal looks that sit side by side.
                    let number = canonical
                        .iter()
                        .take(MAX_LOOKS_COMPARED)
                        .enumerate()
                        .find_map(|(number, &i)| {
                            let previous = looks.get(&i)?;
                            equal(&previous.0, &look.0).then_some(number)
                        })
                        .unwrap_or(canonical.len());
                    if number == canonical.len() {
                        canonical.push(at);
                    }
                    looks.insert(at, (look.0, charset, number));
                    charset
                }
            };
            // A character in another look ends the run; one in a style that looks the same goes on
            // with it, so that the two units of a surrogate pair stay together.
            // The low unit of a surrogate pair stays in the run of its high unit, whatever its
            // style, so that the pair decodes as one character.
            let low_of_pair = matches!(unit, text::Unit::Wide(0xdc00..=0xdfff)) && units.last().is_some_and(|u| (0xd800..=0xdbff).contains(u));
            if last != Some(at) && !low_of_pair {
                let look = |i: Option<usize>| i.and_then(|i| looks.get(&i));
                if !look(last).zip(look(Some(at))).is_some_and(|(a, b)| a.2 == b.2) {
                    flush(&mut runs, &mut source, &mut units, look(last).map(|l| &l.0), self.budget, self.warn);
                }
                last = Some(at);
            }
            match unit {
                text::Unit::Byte(b'\r') | text::Unit::Wide(0x0d) => units.push(u16::from(b'\n')),
                text::Unit::Byte(b) => {
                    if b >= 0x80 && text::multibyte(charset) {
                        push(self.warn, Warning::UnsupportedObjects);
                    }
                    units.extend(text::byte_char(charset, b).encode_utf16(&mut [0; 2]).iter());
                }
                text::Unit::Wide(u) => units.push(u),
            }
        }
        let look = last.and_then(|l| looks.get(&l)).map(|l| &l.0);
        flush(&mut runs, &mut source, &mut units, look, self.budget, self.warn);
        runs
    }

    /// The name of font record `font` (R85). The record in character set `charset` names it, else
    /// any record of the font: files list a font once for each character set its text uses.
    fn font_name(&self, font: u16, charset: u16) -> Option<Arc<str>> {
        self.font_names.get(&(font, charset)).or_else(|| self.font_ids.get(&font)).cloned()
    }

    /// The appearance of characters of `script` and the character set that reads their bytes: the
    /// font that `base`, the fonts of the paragraph's style, gives the script, with what `own` sets
    /// over it. A script whose font has no record takes the Latin one. Fills and outlines that
    /// `own` names come from their records, others are the object's. Underline, overline,
    /// strikethrough and script position in the chosen flags, and a turn or shift of the
    /// character (R82, R84, R85), are not read and give the unsupported-objects warning; the case
    /// bits above them are not read either, and give none. A size that is not above 0 is damage:
    /// a character style's is taken as not set, and a paragraph style's gives the Latin size, or
    /// none when that is not above 0 either.
    fn look(
        &mut self,
        own: Option<&text::CharStyle>,
        base: Option<ScriptFonts>,
        script: Script,
        fill: Option<&Color>,
        outline: Option<&Rc<Outline>>,
    ) -> (Look, u16) {
        let read_in = byte_set(own, base);
        let own = own.copied().unwrap_or_default();
        let latin = base.map(|b| b[Script::Latin as usize]);
        let base = base.map(|b| b[script as usize]).filter(|b| self.font_name(b.font, b.charset).is_some()).or(latin);
        // A character style that turns or shifts the character is not read (R82).
        if own.moved {
            push(self.warn, Warning::UnsupportedObjects);
        }
        let font = own.font.or(base.map(|b| (b.font, b.charset)));
        let flags = own.style.or(base.map(|b| b.style)).unwrap_or(0);
        // After the 18 style bits come underline, overline and strikethrough (3 bits each), then
        // script position (2 bits); the 3 bits above them, which hold the case, do not count
        // here (R85).
        if flags & 0x1ffc_0000 != 0 {
            push(self.warn, Warning::UnsupportedObjects);
        }
        let (weight, italic) = text::weight(flags);
        // A size that is not above 0 is damage: the character style's is taken as not set, and the
        // paragraph style's gives the Latin size when that is above 0.
        let own_size = own.size.filter(|s| *s > 0.0);
        let base_size = base.map(|b| b.size);
        if own.size.is_some_and(|s| s <= 0.0) || (own_size.is_none() && base_size.is_some_and(|s| s <= 0.0)) {
            push(self.warn, Warning::Damaged);
        }
        let size = own_size.or(base_size.filter(|s| *s > 0.0)).or(latin.map(|l| l.size).filter(|s| *s > 0.0));
        let look = Look {
            font: font.and_then(|(font, charset)| self.font_name(font, charset)),
            size,
            weight,
            italic,
            fill: match own.fill {
                Some(id) => self.fill(id),
                None => fill.cloned(),
            },
            outline: match own.outline {
                Some(id) => self.text_outline(id),
                None => outline.cloned(),
            },
        };
        (look, read_in)
    }

    /// Whether the clipped group `id` holds objects, and guidelines, as [`holds_objects`] says,
    /// looked at the first time a bitmap names it. A group that is missing counts as holding
    /// objects.
    fn clip_holds_objects(&mut self, id: u32) -> (bool, bool) {
        if let Some(&holds) = self.clip_holds.get(&id) {
            return holds;
        }
        let Some(&g) = self.clips.get(&id) else {
            return (true, false);
        };
        let holds = holds_objects(self.ix, &self.p, &self.budget.limits, g);
        self.clip_holds.insert(id, holds);
        holds
    }

    /// The record id that argument `b` names; an argument too short for one is damage.
    fn id(&mut self, b: &[u8]) -> Option<u32> {
        let id = id_of(b);
        if id.is_none() {
            push(self.warn, Warning::Damaged);
        }
        id
    }

    /// A u16 id at the start of argument `b`; an argument too short for one is damage.
    fn short_id(&mut self, b: &[u8]) -> Option<u32> {
        let id = Rd::new(b).u16().map(u32::from);
        if id.is_none() {
            push(self.warn, Warning::Damaged);
        }
        id
    }

    /// Whether the object's fill rule is nonzero: byte 0 of argument 14001 set (R52). Without the
    /// argument the fill is even-odd; an argument without its byte is damage.
    fn nonzero(&mut self, loda: &Loda) -> bool {
        let Some(b) = loda.arg(ARG_WINDING) else { return false };
        match b.first() {
            Some(v) => *v != 0,
            None => {
                push(self.warn, Warning::Damaged);
                false
            }
        }
    }

    /// The fill or outline record that style `id` names; a style table that doesn't parse is
    /// damage, and the object is drawn without it.
    fn style_entry(&mut self, id: u32, entry: fn(&Styles, u32) -> Option<u32>) -> Option<u32> {
        match &self.styles {
            Ok(s) => entry(s, id),
            Err(()) => {
                push(self.warn, Warning::Damaged);
                None
            }
        }
    }

    /// A version 3 object, whose transforms, fill and outline are arguments of its own record
    /// (R33, R34, R35). A fill or an outline that is there but can't be read is damage.
    fn inline_object(&mut self, loda: &Loda, outer: &Matrix, flags: Flags) -> Option<Object> {
        let own = match loda.arg(ARG_TRANSFORMS) {
            None => Matrix::IDENTITY,
            Some(arg) => self.placement(arg),
        };
        let geometry = self.geometry(loda)?;
        let fill = loda.arg(ARG_FILL).and_then(|b| {
            let read = inline::fill(b, &self.p, self.warn);
            if read.is_none() {
                push(self.warn, Warning::Damaged);
            }
            read.flatten()
        });
        let outline = loda.arg(ARG_OUTLINE).and_then(|b| {
            let read = inline::outline(b, &self.p, self.warn);
            if read.is_none() {
                push(self.warn, Warning::Damaged);
            }
            read.flatten()
        });
        // Past the dashes a read takes, the outline is solid.
        let outline = outline.map(|(mut o, heads)| {
            if !o.dashes.is_empty() && !self.budget.take_dashes(o.dashes.len()) {
                o.dashes = Vec::new();
                push(self.warn, Warning::TooDeep);
            }
            (o, heads)
        });
        let arrowheads = match &outline {
            Some((_, heads)) if has_ends(&geometry) => self.both_heads(*heads),
            _ => Arrowheads::default(),
        };
        let nonzero = self.nonzero(loda);
        let outline = outline.map(|(o, _)| o);
        let shape = Shape { arrowheads, nonzero, flags, ..Shape::new(geometry, outer.after(&own), fill, outline) };
        Some(Object::Shape(Box::new(shape)))
    }

    /// The shape of an object; `None`, counted as an object not mapped, for an object whose shape
    /// is not read. A shape read from a list of points cut short counts as misplaced.
    fn geometry(&mut self, loda: &Loda) -> Option<Geometry> {
        // The shape's own warnings alone tell whether it is damaged.
        let before = std::mem::take(self.warn);
        let g = self.shape_of(loda);
        let own = std::mem::replace(self.warn, before);
        if g.is_none() {
            self.dropped += 1;
        } else if own.contains(&Warning::Damaged) {
            self.misplaced += 1;
        }
        for w in own {
            push(self.warn, w);
        }
        g
    }

    fn shape_of(&mut self, loda: &Loda) -> Option<Geometry> {
        let coords = loda.arg(ARG_COORDS);
        // Version 3 counts the first object types from 0, one below the later numbers (R32).
        let kind = if self.p.types_from_zero && loda.kind <= 4 { loda.kind + 1 } else { loda.kind };
        // A shape without its coordinates, or a polygon without its sides, is damage like a shape
        // whose coordinates can't be read; one left out at the coordinate limit is not.
        self.budget.coordinates_refused();
        let g = match kind {
            RECTANGLE => coords.and_then(|c| geometry::rect(c, &self.p)),
            ELLIPSE => coords.and_then(|c| geometry::ellipse(c, &self.p)),
            CURVE => coords.and_then(|c| geometry::point_list(c, &self.p, self.budget, self.warn)).map(Geometry::Path),
            PATH if self.p.paths => coords.and_then(|c| geometry::path_record(c, &self.p, self.budget, self.warn)).map(Geometry::Path),
            POLYGON => match loda.arg(ARG_POLYGON) {
                Some(sides) => coords
                    .and_then(|c| geometry::point_list(c, &self.p, self.budget, self.warn))
                    .and_then(|base| geometry::polygon(&base, sides, &self.p, self.budget, self.warn)),
                None => {
                    push(self.warn, Warning::Damaged);
                    return None;
                }
            },
            other => {
                push(self.warn, Warning::UnsupportedObjects);
                let count = match other {
                    text::ARTISTIC | text::PARAGRAPH => &mut self.left_out.text,
                    BITMAP => &mut self.left_out.bitmaps,
                    _ => &mut self.left_out.other,
                };
                *count += 1;
                // A text or bitmap object not read names a group like one that is: the group is
                // left out with it.
                if matches!(other, text::ARTISTIC | text::PARAGRAPH | BITMAP) {
                    self.left_out_group(loda);
                }
                return None;
            }
        };
        if g.is_none() && !self.budget.coordinates_refused() {
            push(self.warn, Warning::Damaged);
        }
        g
    }

    /// The fill color of text or of a bitmap. Tiles and fountains are read on shapes alone:
    /// elsewhere they are no fill, with the unsupported-fills warning.
    fn fill(&mut self, id: u32) -> Option<Color> {
        // Its stops are not decoded: they would take from the limit of the shapes after it.
        if self.fill_chunks.get(&id).is_some_and(|f| records::is_fountain(self.ix.data(f.chunk), &self.p)) {
            push(self.warn, Warning::UnsupportedFills);
            return None;
        }
        match self.fill_record(id) {
            Fill::None => None,
            Fill::Uniform(c) => Some(c),
            Fill::Fountain(_) | Fill::Tiles(_) | Fill::VectorTiles(_) => {
                push(self.warn, Warning::UnsupportedFills);
                None
            }
        }
    }

    /// What the fill record `id` holds, decoded once.
    fn fill_record(&mut self, id: u32) -> Fill {
        if let Some(f) = self.fills.get(&id) {
            return f.clone();
        }
        // A record that is missing or can't be read is damage, and the shape is drawn without a
        // fill; id 0 without a record is no fill.
        if id != 0 && !self.fill_chunks.contains_key(&id) {
            push(self.warn, Warning::Damaged);
        }
        let read = self.fill_chunks.get(&id).map_or(Fill::None, |chunk| {
            records::fill(self.ix.data(chunk.chunk), &self.p, self.budget, self.warn).map_or_else(
                || {
                    push(self.warn, Warning::Damaged);
                    Fill::None
                },
                |(_, f)| f,
            )
        });
        self.fills.insert(id, read.clone());
        read
    }

    /// The outline of record `id`. Its dashes count toward the read's dashes for every shape that
    /// uses it; past them the shape's outline is solid.
    fn outline(&mut self, id: u32) -> Option<Outline> {
        self.load_outline(id);
        let o = self.outlines.get_mut(&id)?.as_mut()?;
        // The dashes left only shrink, so an outline refused once is refused for every later
        // shape: its dashes are dropped from the cache, and later shapes take it solid.
        if !o.dashes.is_empty() && !self.budget.take_dashes(o.dashes.len()) {
            *o = Rc::new(copy_outline(o, false));
            push(self.warn, Warning::TooDeep);
        }
        Some(copy_outline(o, true))
    }

    /// The outline of record `id` as [`Ctx::outline`] reads it, without counting its dashes: text
    /// counts them for each run that uses it.
    fn text_outline(&mut self, id: u32) -> Option<Rc<Outline>> {
        self.load_outline(id);
        self.outlines.get(&id)?.clone()
    }

    /// The arrowheads that outline record `id`, read by now, names.
    fn arrowheads(&mut self, id: u32) -> Arrowheads {
        let named = self.heads.named.get(&id).copied().unwrap_or_default();
        self.both_heads(named)
    }

    /// The arrowheads of the ids `start` and `end`.
    fn both_heads(&mut self, [start, end]: [u32; 2]) -> Arrowheads {
        Arrowheads { start: self.head(start), end: self.head(end) }
    }

    /// Arrowhead `id`, decoded once however many outlines name it; 0 is none. One that the file
    /// does not hold or that can't be read is left out, with a warning.
    fn head(&mut self, id: u32) -> Option<Arc<Arrowhead>> {
        if id == 0 {
            return None;
        }
        if let Some(read) = self.heads.read.get(&id) {
            return read.clone();
        }
        while !self.heads.chunks.contains_key(&id) {
            let Some(c) = self.heads.list.next() else { break };
            if let Some(k) = self.ix.record_id(c) {
                self.heads.chunks.entry(k & self.p.head_ids).or_insert(c);
            }
        }
        let head = self.heads.chunks.get(&id).and_then(|c| HeadChunk::new(&c.id, self.ix.data(c), &self.p));
        let read = match head.map(|(_, head)| head.read(self.budget)) {
            None => {
                push(self.warn, Warning::Arrowheads);
                None
            }
            Some(Ok(head)) => head.map(Arc::new),
            Some(Err(fault)) => {
                self.fault(fault, Warning::Arrowheads);
                None
            }
        };
        self.heads.read.insert(id, read.clone());
        read
    }

    /// Reads the outline of record `id` into the cache the first time it is asked for.
    fn load_outline(&mut self, id: u32) {
        if !self.outlines.contains_key(&id) {
            // A record that is missing is damage, as one that can't be read is; id 0 without a
            // record is no outline.
            if id != 0 && !self.outline_chunks.contains_key(&id) {
                push(self.warn, Warning::Damaged);
            }
            let read = self.outline_chunks.get(&id).and_then(|c| {
                let read = records::outline(self.ix.data(c), &self.p, self.warn);
                if read.is_none() {
                    push(self.warn, Warning::Damaged);
                }
                read.and_then(|r| {
                    if r.heads != [0, 0] {
                        self.heads.named.insert(id, r.heads);
                    }
                    r.outline
                })
            });
            // An outline with more dashes than the read may still take is kept solid.
            let read = read.map(|mut o| {
                if o.dashes.len() > self.budget.dashes_left() {
                    o.dashes = Vec::new();
                    push(self.warn, Warning::TooDeep);
                }
                Rc::new(o)
            });
            self.outlines.insert(id, read);
        }
    }
}

/// The ends that an object's argument 12010 records for its linear fountain fill (R101).
fn recorded_ends(bytes: &[u8], p: &Profile) -> Option<[Pt; 2]> {
    if p.short || bytes.len() != 24 {
        return None;
    }
    let mut r = Rd::at(bytes, 4);
    if r.u16()? != 1 {
        return None;
    }
    r.skip(2)?;
    let mut point = || Some(Pt { x: records::coord(&mut r, p)?, y: records::coord(&mut r, p)? });
    let (a, b) = (point()?, point()?);
    (a != b).then_some([a, b])
}

/// The outline that the coordinates of a bitmap object crop its bitmap to (R100), in the space of its
/// `w` by `h` pixels, which the object lays from (`x1`, `y1`) to (`x2`, `y2`), without the parts that
/// cancel each other by the even-odd rule. A path without subpaths, which shows none of the bitmap,
/// for one whose outlines all cancel. `None` without one, for one around the whole bitmap, and, with
/// a warning, for one that can't be read, is past the limit of points, is open or whose outlines
/// enclose no area. Only the points of one that is kept count toward those of the drawing's curves.
fn bitmap_clip(
    coords: &[u8],
    [x1, y1, x2, y2]: [f64; 4],
    (w, h): (f64, f64),
    p: &Profile,
    budget: &mut Budget,
    warn: &mut Vec<Warning>,
) -> Option<Path> {
    let bytes = coords.get(BITMAP_PATH_AT..).filter(|b| !b.is_empty())?;
    let Some(count) = Rd::new(bytes).u32() else {
        push(warn, Warning::Damaged);
        return None;
    };
    if count == 0 {
        return None;
    }
    if u64::from(count) * (2 * p.word() + 1) as u64 + 4 > bytes.len() as u64 {
        push(warn, Warning::Damaged);
        return None;
    }
    // An outline that crops nothing leaves the limit to those that do. A box has a point for each
    // corner, and may have one more back at the first.
    let whole = |path: &Path| path.subpaths.iter().all(|s| s.closed) && is_box(path, [x1, y1, x2, y2]);
    if geometry::short_point_list(bytes, p, 5).is_some_and(|path| whole(&path)) {
        return None;
    }
    budget.swap_crops();
    let clip = geometry::point_list(bytes, p, budget, warn);
    // Points refused here are not those of the next shape.
    budget.coordinates_refused();
    budget.swap_crops();
    let clip = clip?;
    let closed = clip.subpaths.iter().all(|s| s.closed);
    let Some(mut clip) = closed.then_some(clip).and_then(|clip| crop::boundary(clip, p.unit())) else {
        push(warn, Warning::Damaged);
        return None;
    };
    if clip.subpaths.is_empty() {
        return Some(clip);
    }
    if is_box(&clip, [x1, y1, x2, y2]) {
        return None;
    }
    if !budget.take_coordinates(count as usize) {
        budget.coordinates_refused();
        push(warn, Warning::TooDeep);
        return None;
    }
    let pixel = |at: Pt| Pt { x: (at.x - x1) * w / (x2 - x1), y: (at.y - y1) * h / (y2 - y1) };
    for s in &mut clip.subpaths {
        s.start = pixel(s.start);
        for seg in &mut s.segments {
            *seg = match *seg {
                Segment::Line(to) => Segment::Line(pixel(to)),
                Segment::Cubic(a, b, to) => Segment::Cubic(pixel(a), pixel(b), pixel(to)),
            };
        }
    }
    Some(clip)
}

/// Whether `path` is the box from (`x1`, `y1`) to (`x2`, `y2`), drawn from any corner either way
/// round.
fn is_box(path: &Path, [x1, y1, x2, y2]: [f64; 4]) -> bool {
    let [s] = path.subpaths.as_slice() else { return false };
    let lines = match s.segments.as_slice() {
        [lines @ .., Segment::Line(last)] if lines.len() == 3 && *last == s.start => lines,
        lines => lines,
    };
    let [Segment::Line(a), Segment::Line(b), Segment::Line(c)] = *lines else { return false };
    let corners = [(x1, y1), (x2, y1), (x2, y2), (x1, y2)].map(|(x, y)| Pt { x, y });
    let drawn = [s.start, a, b, c];
    (0..4).any(|from| [1, 3].into_iter().any(|step| (0..4).all(|i| drawn[i] == corners[(from + step * i) % 4])))
}

/// Ends the run of `units` in the look `look`: it joins the last of `runs` when that one looks
/// the same and takes its outline from the same record as `look`. `source` holds the outline the
/// last run was made from. A new run takes its dashes from `budget` before copying them; when
/// refused, it takes a solid outline and gives the limit warning.
fn flush(
    runs: &mut Vec<Run>,
    source: &mut Option<Rc<Outline>>,
    units: &mut Vec<u16>,
    look: Option<&Look>,
    budget: &mut Budget,
    warn: &mut Vec<Warning>,
) {
    let Some(look) = look.filter(|_| !units.is_empty()) else { return };
    let chars = String::from_utf16_lossy(units);
    units.clear();
    match runs.last_mut() {
        Some(last) if same_run_look(last, source.as_ref(), look) => last.text.push_str(&chars),
        _ => {
            source.clone_from(&look.outline);
            let outline = look.outline.as_ref().map(|o| {
                let allowed = budget.take_dashes(o.dashes.len());
                if !allowed {
                    push(warn, Warning::TooDeep);
                }
                copy_outline(o, allowed)
            });
            runs.push(Run {
                text: chars,
                font: look.font.clone(),
                size: look.size,
                weight: look.weight,
                italic: look.italic,
                fill: look.fill.clone(),
                outline,
            });
        }
    }
}

/// The character set that reads the bytes of a character style of versions 7 to 15: the one it sets
/// (R82), else that of the Latin font of its paragraph's style (R84).
fn byte_set(own: Option<&text::CharStyle>, base: Option<ScriptFonts>) -> u16 {
    match own.and_then(|s| s.font) {
        Some((_, charset)) => charset,
        None => base.map_or(0, |b| b[Script::Latin as usize].charset),
    }
}

/// Whether two resolved looks match. Outlines are compared through `eq`, which compares each
/// pair's values once in a read.
fn same_look(a: &Look, b: &Look, eq: &mut OutlineEq) -> bool {
    a.font == b.font
        && a.size == b.size
        && a.weight == b.weight
        && a.italic == b.italic
        && a.fill == b.fill
        && match (&a.outline, &b.outline) {
            (Some(a), Some(b)) => eq.equal(a, b),
            (None, None) => true,
            _ => false,
        }
}

/// Whether an output run, made from the outline `source`, matches a resolved look, whatever its
/// characters. Outlines match when they are the same record's, so that the check does not compare
/// dashes.
fn same_run_look(a: &Run, source: Option<&Rc<Outline>>, b: &Look) -> bool {
    a.font == b.font
        && a.size == b.size
        && a.weight == b.weight
        && a.italic == b.italic
        && a.fill == b.fill
        && match (source, &b.outline) {
            (Some(s), Some(o)) => Rc::ptr_eq(s, o),
            (None, None) => true,
            _ => false,
        }
}

#[cfg(test)]
std::thread_local! {
    static DASHES_COPIED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static OUTLINES_COMPARED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static TEXTS_PARSED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Copies an outline, including its dashes only when the budget allows them.
fn copy_outline(o: &Outline, dashes: bool) -> Outline {
    let dashes = if dashes {
        #[cfg(test)]
        DASHES_COPIED.with(|count| count.set(count.get().saturating_add(o.dashes.len())));
        o.dashes.clone()
    } else {
        Vec::new()
    };
    Outline { width: o.width, color: o.color.clone(), cap: o.cap, join: o.join, dashes, behind_fill: o.behind_fill, scale_with: o.scale_with }
}

/// A fill or outline argument: the record id (R20).
fn id_of(b: &[u8]) -> Option<u32> {
    Rd::new(b).u32()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_object_walk_stops_after_the_source_refuses_a_picture() {
        use std::io;

        use crate::input::{Bytes, File};
        use crate::{ReadAt, synth};

        struct RefusesMemory;

        impl ReadAt for RefusesMemory {
            fn len(&self) -> u64 {
                0
            }

            fn read_at(&self, _: u64, _: &mut [u8]) -> io::Result<()> {
                Err(io::ErrorKind::Unsupported.into())
            }

            fn check_memory(&self, _: usize) -> io::Result<()> {
                Err(io::ErrorKind::OutOfMemory.into())
            }
        }

        let v = synth::V(1300);
        let bitmap = synth::Bitmap { model: 1, bpp: 24, width: 1, height: 1, palette: vec![], rows: vec![vec![1, 2, 3]] };
        let picture = synth::bitmap_object(v, 1, (0.0, 10.0), (10.0, 0.0), None);
        let shape = synth::object(v, RECTANGLE, &[(ARG_COORDS, v.rect(10.0, 10.0, 0.0))], None);
        let layer = synth::layer(v, [0, 0, 0, 0x98], "Art", vec![picture, shape.clone(), shape]);
        let bytes = synth::riff(v.0, &[synth::list(b"bmpt", vec![synth::bmp(v, 1, &bitmap, None)]), synth::page(false, vec![layer])]);
        let file = File::new(&RefusesMemory, 0);
        let mut budget = Budget::new(crate::Limits::default());
        let mut warn = Vec::new();
        let ix = Index::build(Bytes::Unpacked(&bytes, &file), None, &mut budget, &mut warn).unwrap();

        assert!(matches!(drawing(&ix, &mut budget, &mut warn, Extent::Drawing), Err(Error::Limit("memory"))));
        // Visiting either later shape would report damage because its bytes could no longer be read.
        assert_eq!(warn, [Warning::TooDeep]);
    }

    /// Alternating styles with the same look compare their dashes only when first resolved.
    #[test]
    fn paragraph_compares_matching_looks_once_per_style() {
        use crate::model::{Cap, Join};
        let file = crate::synth::riff(1200, &[]);
        let mut budget = Budget::new(crate::Limits::default());
        let mut warn = Vec::new();
        let ix = crate::riff::Index::build(&file, None, &mut budget, &mut warn).unwrap();
        let mut cx = Ctx {
            ix: &ix,
            p: layout::for_version(1200).unwrap(),
            blends: BlendRead::new(budget.limits, false),
            budget: &mut budget,
            warn: &mut warn,
            fill_chunks: HashMap::new(),
            outline_chunks: HashMap::new(),
            fills: HashMap::new(),
            outlines: HashMap::new(),
            heads: Heads::default(),
            bitmap_list: Vec::new(),
            bitmap_next: 0,
            bitmap_chunks: HashMap::new(),
            bitmaps: HashMap::new(),
            mono_shown: HashMap::new(),
            pattern_list: Vec::new().into_iter(),
            pattern_chunks: HashMap::new(),
            patterns: HashMap::new(),
            vectors: Vectors::default(),
            links: LinkTable::new(None),
            styles: Ok(Styles::default()),
            clips: HashMap::new(),
            clip_holds: HashMap::new(),
            open_clips: Vec::new(),
            clip_cut: false,
            own: HashMap::new(),
            trfds: HashMap::new(),
            texts: HashMap::new(),
            left_out: LeftOut::default(),
            dropped: 0,
            misplaced: 0,
            texts_kept: 0,
            texts_unkept: HashMap::new(),
            font_names: HashMap::new(),
            font_ids: HashMap::new(),
            json_fonts: HashMap::new(),
            font_chunks: Vec::new(),
            outline_eq: OutlineEq::default(),
        };
        let outline = Rc::new(Outline {
            width: 1.0,
            color: Color::Gray(0.0),
            cap: Cap::Round,
            join: Join::Bevel,
            dashes: vec![1.0; 65_535],
            behind_fill: false,
            scale_with: true,
        });
        let para = text::Para {
            style: 0,
            styles: vec![text::CharStyle::default(); 2],
            chars: (0..300).flat_map(|_| [(0, text::Unit::Wide(0xd83d)), (1, text::Unit::Wide(0xde00))]).collect(),
        };
        let mut comparisons = 0;
        let mut eq = OutlineEq::default();
        let paragraph = cx.paragraph_with(&para, None, Some(&outline), |a, b| {
            comparisons += 1;
            same_look(a, b, &mut eq)
        });
        assert!(comparisons > 0);
        assert!(comparisons <= para.styles.len(), "{comparisons} look comparisons for {} styles", para.styles.len());
        assert_eq!(paragraph.runs.len(), 1);
        assert_eq!(paragraph.runs[0].text, "\u{1f600}".repeat(300));
        assert_eq!(paragraph.runs[0].outline.as_ref(), Some(outline.as_ref()));
        assert!(cx.warn.is_empty());
    }

    /// A paragraph of many character styles, each a look of its own, compares each new one with a
    /// bounded number of earlier looks, and equal looks past that bound still join into one run.
    #[test]
    fn paragraph_compares_each_new_look_with_a_bounded_number_of_earlier_ones() {
        let file = crate::synth::riff(1200, &[]);
        let mut budget = Budget::new(crate::Limits::default());
        let mut warn = Vec::new();
        let ix = crate::riff::Index::build(&file, None, &mut budget, &mut warn).unwrap();
        let mut cx = Ctx {
            ix: &ix,
            p: layout::for_version(1200).unwrap(),
            blends: BlendRead::new(budget.limits, false),
            budget: &mut budget,
            warn: &mut warn,
            fill_chunks: HashMap::new(),
            outline_chunks: HashMap::new(),
            fills: HashMap::new(),
            outlines: HashMap::new(),
            heads: Heads::default(),
            bitmap_list: Vec::new(),
            bitmap_next: 0,
            bitmap_chunks: HashMap::new(),
            bitmaps: HashMap::new(),
            mono_shown: HashMap::new(),
            pattern_list: Vec::new().into_iter(),
            pattern_chunks: HashMap::new(),
            patterns: HashMap::new(),
            vectors: Vectors::default(),
            links: LinkTable::new(None),
            styles: Ok(Styles::default()),
            clips: HashMap::new(),
            clip_holds: HashMap::new(),
            open_clips: Vec::new(),
            clip_cut: false,
            own: HashMap::new(),
            trfds: HashMap::new(),
            texts: HashMap::new(),
            left_out: LeftOut::default(),
            dropped: 0,
            misplaced: 0,
            texts_kept: 0,
            texts_unkept: HashMap::new(),
            font_names: HashMap::new(),
            font_ids: HashMap::new(),
            json_fonts: HashMap::new(),
            font_chunks: Vec::new(),
            outline_eq: OutlineEq::default(),
        };
        let count = 20_000;
        // A style for each of `count` sizes, then two more in the last size.
        let mut styles: Vec<text::CharStyle> =
            (0..count).map(|i| text::CharStyle { size: Some(8.0 + i as f64 * 0.01), ..text::CharStyle::default() }).collect();
        styles.extend([styles[count - 1]; 2]);
        let mut chars: Vec<(usize, text::Unit)> = (0..count).map(|i| (i, text::Unit::Byte(b'a'))).collect();
        chars.extend([(count, text::Unit::Byte(b'x')), (count + 1, text::Unit::Byte(b'y'))]);
        let para = text::Para { style: 0, chars, styles };
        let mut comparisons = 0usize;
        let mut eq = OutlineEq::default();
        let paragraph = cx.paragraph_with(&para, None, None, |a, b| {
            comparisons += 1;
            same_look(a, b, &mut eq)
        });
        let styles = para.styles.len();
        assert!(comparisons > 0);
        assert!(comparisons <= MAX_LOOKS_COMPARED * styles, "{comparisons} look comparisons for {styles} styles");
        // Each size is a run of its own, and the last two styles, whose looks the scan past the bound
        // does not find, still join the run of the look they equal.
        assert_eq!(paragraph.runs.len(), count);
        assert!(paragraph.runs[..count - 1].iter().all(|r| r.text == "a"));
        assert_eq!(paragraph.runs[count - 1].text, "axy");
        assert!(cx.warn.is_empty());
    }

    /// Two outline records that differ only in their last dash are compared by value once in a
    /// read, however many paragraphs set them side by side.
    #[test]
    fn outlines_are_compared_once_across_paragraphs() {
        use crate::model::{Cap, Join};
        let file = crate::synth::riff(1200, &[]);
        let mut budget = Budget::new(crate::Limits::default());
        let mut warn = Vec::new();
        let ix = crate::riff::Index::build(&file, None, &mut budget, &mut warn).unwrap();
        let mut cx = Ctx {
            ix: &ix,
            p: layout::for_version(1200).unwrap(),
            blends: BlendRead::new(budget.limits, false),
            budget: &mut budget,
            warn: &mut warn,
            fill_chunks: HashMap::new(),
            outline_chunks: HashMap::new(),
            fills: HashMap::new(),
            outlines: HashMap::new(),
            heads: Heads::default(),
            bitmap_list: Vec::new(),
            bitmap_next: 0,
            bitmap_chunks: HashMap::new(),
            bitmaps: HashMap::new(),
            mono_shown: HashMap::new(),
            pattern_list: Vec::new().into_iter(),
            pattern_chunks: HashMap::new(),
            patterns: HashMap::new(),
            vectors: Vectors::default(),
            links: LinkTable::new(None),
            styles: Ok(Styles::default()),
            clips: HashMap::new(),
            clip_holds: HashMap::new(),
            open_clips: Vec::new(),
            clip_cut: false,
            own: HashMap::new(),
            trfds: HashMap::new(),
            texts: HashMap::new(),
            left_out: LeftOut::default(),
            dropped: 0,
            misplaced: 0,
            texts_kept: 0,
            texts_unkept: HashMap::new(),
            font_names: HashMap::new(),
            font_ids: HashMap::new(),
            json_fonts: HashMap::new(),
            font_chunks: Vec::new(),
            outline_eq: OutlineEq::default(),
        };
        let outline = |last: f64| {
            let mut dashes = vec![1.0; 1_000];
            dashes.push(last);
            Rc::new(Outline { width: 1.0, color: Color::Gray(0.0), cap: Cap::Round, join: Join::Bevel, dashes, behind_fill: false, scale_with: true })
        };
        let object = outline(1.0);
        cx.outlines.insert(7, Some(outline(2.0)));
        let para = text::Para {
            style: 0,
            styles: vec![text::CharStyle::default(), text::CharStyle { outline: Some(7), ..text::CharStyle::default() }],
            chars: vec![(0, text::Unit::Byte(b'a')), (1, text::Unit::Byte(b'b'))],
        };
        OUTLINES_COMPARED.with(|count| count.set(0));
        for _ in 0..100 {
            let paragraph = cx.paragraph(&para, None, Some(&object));
            assert_eq!(paragraph.runs.len(), 2);
        }
        assert_eq!(OUTLINES_COMPARED.with(|count| count.get()), 1);
    }

    /// Past the distinct outline values a read compares, ending a run does not compare dashes:
    /// characters that alternate between two records of the same outline stay in runs of their
    /// own record's.
    #[test]
    fn runs_past_the_outline_values_compared_join_by_record() {
        use crate::model::{Cap, Join};
        let file = crate::synth::riff(1200, &[]);
        let mut budget = Budget::new(crate::Limits::default());
        let mut warn = Vec::new();
        let ix = crate::riff::Index::build(&file, None, &mut budget, &mut warn).unwrap();
        let mut cx = Ctx {
            ix: &ix,
            p: layout::for_version(1200).unwrap(),
            blends: BlendRead::new(budget.limits, false),
            budget: &mut budget,
            warn: &mut warn,
            fill_chunks: HashMap::new(),
            outline_chunks: HashMap::new(),
            fills: HashMap::new(),
            outlines: HashMap::new(),
            heads: Heads::default(),
            bitmap_list: Vec::new(),
            bitmap_next: 0,
            bitmap_chunks: HashMap::new(),
            bitmaps: HashMap::new(),
            mono_shown: HashMap::new(),
            pattern_list: Vec::new().into_iter(),
            pattern_chunks: HashMap::new(),
            patterns: HashMap::new(),
            vectors: Vectors::default(),
            links: LinkTable::new(None),
            styles: Ok(Styles::default()),
            clips: HashMap::new(),
            clip_holds: HashMap::new(),
            open_clips: Vec::new(),
            clip_cut: false,
            own: HashMap::new(),
            trfds: HashMap::new(),
            texts: HashMap::new(),
            left_out: LeftOut::default(),
            dropped: 0,
            misplaced: 0,
            texts_kept: 0,
            texts_unkept: HashMap::new(),
            font_names: HashMap::new(),
            font_ids: HashMap::new(),
            json_fonts: HashMap::new(),
            font_chunks: Vec::new(),
            outline_eq: OutlineEq::default(),
        };
        let outline = |width: f64, dashes: usize| {
            Rc::new(Outline {
                width,
                color: Color::Gray(0.0),
                cap: Cap::Round,
                join: Join::Bevel,
                dashes: vec![1.0; dashes],
                behind_fill: false,
                scale_with: true,
            })
        };
        for i in 0..MAX_OUTLINE_VALUES {
            cx.outline_eq.number(&outline(i as f64 + 2.0, 0));
        }
        cx.outlines.insert(7, Some(outline(1.0, 1_000)));
        cx.outlines.insert(8, Some(outline(1.0, 1_000)));
        let styles = [7, 8].map(|id| text::CharStyle { outline: Some(id), ..text::CharStyle::default() });
        let para = text::Para {
            style: 0,
            styles: vec![text::CharStyle::default(), styles[0], styles[1]],
            chars: (0..4).flat_map(|_| [(1, text::Unit::Byte(b'a')), (2, text::Unit::Byte(b'b'))]).collect(),
        };
        let paragraph = cx.paragraph(&para, None, None);
        let texts: Vec<&str> = paragraph.runs.iter().map(|r| r.text.as_str()).collect();
        assert_eq!(texts, ["a", "b", "a", "b", "a", "b", "a", "b"]);
    }

    /// Past the distinct outline values a read compares, a new outline is numbered without
    /// comparing it with any of them, even one it equals.
    #[test]
    fn outlines_past_the_values_compared_are_not_compared() {
        use crate::model::{Cap, Join};
        let outline = |width: f64| {
            Rc::new(Outline {
                width,
                color: Color::Gray(0.0),
                cap: Cap::Round,
                join: Join::Bevel,
                dashes: vec![1.0; 1_000],
                behind_fill: false,
                scale_with: true,
            })
        };
        let mut eq = OutlineEq::default();
        for i in 0..MAX_OUTLINE_VALUES {
            eq.number(&outline(i as f64));
        }
        OUTLINES_COMPARED.with(|count| count.set(0));
        assert!(eq.number(&outline(0.0)) >= MAX_OUTLINE_VALUES);
        assert_eq!(OUTLINES_COMPARED.with(|count| count.get()), 0);
    }

    /// A `txsm` chunk that no layout reads is parsed once in a read, however many objects name it.
    #[test]
    fn a_text_chunk_that_does_not_parse_is_parsed_once() {
        let t =
            crate::synth::TxText { frame: 1, artistic: true, on_path: false, frame_34: false, paras: vec![crate::synth::TxPara::plain(1, "four")] };
        let mut body = crate::synth::txsm(crate::synth::V(1100), &t);
        body.pop();
        let file = crate::synth::riff(1100, &[crate::synth::chunk(b"txsm", body)]);
        let mut budget = Budget::new(crate::Limits::default());
        let mut warn = Vec::new();
        let ix = crate::riff::Index::build(&file, None, &mut budget, &mut warn).unwrap();
        let c = ix.root().and_then(|r| ix.children(r).iter().find(|c| &c.id == b"txsm")).unwrap();
        let mut cx = Ctx {
            ix: &ix,
            p: layout::for_version(1100).unwrap(),
            blends: BlendRead::new(budget.limits, false),
            budget: &mut budget,
            warn: &mut warn,
            fill_chunks: HashMap::new(),
            outline_chunks: HashMap::new(),
            fills: HashMap::new(),
            outlines: HashMap::new(),
            heads: Heads::default(),
            bitmap_list: Vec::new(),
            bitmap_next: 0,
            bitmap_chunks: HashMap::new(),
            bitmaps: HashMap::new(),
            mono_shown: HashMap::new(),
            pattern_list: Vec::new().into_iter(),
            pattern_chunks: HashMap::new(),
            patterns: HashMap::new(),
            vectors: Vectors::default(),
            links: LinkTable::new(None),
            styles: Ok(Styles::default()),
            clips: HashMap::new(),
            clip_holds: HashMap::new(),
            open_clips: Vec::new(),
            clip_cut: false,
            own: HashMap::new(),
            trfds: HashMap::new(),
            texts: HashMap::new(),
            left_out: LeftOut::default(),
            dropped: 0,
            misplaced: 0,
            texts_kept: 0,
            texts_unkept: HashMap::new(),
            font_names: HashMap::new(),
            font_ids: HashMap::new(),
            json_fonts: HashMap::new(),
            font_chunks: Vec::new(),
            outline_eq: OutlineEq::default(),
        };
        TEXTS_PARSED.with(|count| count.set(0));
        for _ in 0..3 {
            assert_eq!(cx.txsm(c).err(), Some(text::Refused::Damaged));
        }
        assert_eq!(TEXTS_PARSED.with(|count| count.get()), 1);
    }

    /// A `txsm` chunk that is read is charged its frames each time a later object names it, so
    /// walking its frames again for every container that names its clipped group is bounded by
    /// the text limit.
    #[test]
    fn a_text_chunk_read_again_is_charged_its_frames() {
        use crate::synth::{Tx16Text, TxPara, TxText, V, txsm, txsm16};
        let t = TxText { frame: 1, artistic: true, on_path: false, frame_34: false, paras: vec![TxPara::plain(1, "four")] };
        assert_charged_its_frames(1100, txsm(V(1100), &t));
        // From version 16 a chunk that is read has one frame.
        for version in [1600, 2400] {
            assert_charged_its_frames(version, txsm16(V(version), &Tx16Text::plain("four", true)));
        }
    }

    /// Reads the `txsm` chunk `body` of `version`, which has one frame and one paragraph, until the
    /// text limit refuses it.
    fn assert_charged_its_frames(version: u16, body: Vec<u8>) {
        let file = crate::synth::riff(version, &[crate::synth::chunk(b"txsm", body)]);
        let mut budget = Budget::new(crate::Limits::default());
        let mut warn = Vec::new();
        let ix = crate::riff::Index::build(&file, None, &mut budget, &mut warn).unwrap();
        let c = ix.root().and_then(|r| ix.children(r).iter().find(|c| &c.id == b"txsm")).unwrap();
        let mut cx = Ctx {
            ix: &ix,
            p: layout::for_version(version).unwrap(),
            blends: BlendRead::new(budget.limits, false),
            budget: &mut budget,
            warn: &mut warn,
            fill_chunks: HashMap::new(),
            outline_chunks: HashMap::new(),
            fills: HashMap::new(),
            outlines: HashMap::new(),
            heads: Heads::default(),
            bitmap_list: Vec::new(),
            bitmap_next: 0,
            bitmap_chunks: HashMap::new(),
            bitmaps: HashMap::new(),
            mono_shown: HashMap::new(),
            pattern_list: Vec::new().into_iter(),
            pattern_chunks: HashMap::new(),
            patterns: HashMap::new(),
            vectors: Vectors::default(),
            links: LinkTable::new(None),
            styles: Ok(Styles::default()),
            clips: HashMap::new(),
            clip_holds: HashMap::new(),
            open_clips: Vec::new(),
            clip_cut: false,
            own: HashMap::new(),
            trfds: HashMap::new(),
            texts: HashMap::new(),
            texts_kept: 0,
            texts_unkept: HashMap::new(),
            left_out: LeftOut::default(),
            dropped: 0,
            misplaced: 0,
            font_names: HashMap::new(),
            font_ids: HashMap::new(),
            json_fonts: HashMap::new(),
            font_chunks: Vec::new(),
            outline_eq: OutlineEq::default(),
        };
        let left = cx.budget.text_left();
        let taken = cx.txsm(c).map(|t| (t.paras.len() + t.styled.len(), t.frames, t.taken));
        assert_eq!(taken.map(|t| (t.0, t.1)), Ok((1, 1)), "{version}");
        let taken = taken.map_or(0, |t| t.2);
        assert!(taken > 0);
        assert_eq!(cx.budget.text_left(), left);
        for _ in 0..2 {
            assert_eq!(cx.txsm(c).map(|t| t.paras.len() + t.styled.len()), Ok(1), "{version}");
        }
        assert_eq!(cx.budget.text_left(), left - 2, "{version}");
        // Once its frames and text no longer fit together, the chunk is refused at the limit
        // without parsing it, and nothing is charged, though the frames alone would fit.
        assert!(cx.budget.take_text(left - 2 - taken));
        TEXTS_PARSED.with(|count| count.set(0));
        for _ in 0..2 {
            assert_eq!(cx.txsm(c).err(), Some(text::Refused::Limit));
        }
        assert_eq!(TEXTS_PARSED.with(|count| count.get()), 0);
        assert_eq!(cx.budget.text_left(), taken);
    }

    /// A `txsm` chunk past the text a read may still take is parsed once in a read, however many
    /// objects name it, and each of them is refused at the limit.
    #[test]
    fn a_text_chunk_past_the_limit_is_parsed_once() {
        let t =
            crate::synth::TxText { frame: 1, artistic: true, on_path: false, frame_34: false, paras: vec![crate::synth::TxPara::plain(1, "four")] };
        let file = crate::synth::riff(1100, &[crate::synth::chunk(b"txsm", crate::synth::txsm(crate::synth::V(1100), &t))]);
        let mut budget = Budget::new(crate::Limits { text: 2, ..crate::Limits::default() });
        let mut warn = Vec::new();
        let ix = crate::riff::Index::build(&file, None, &mut budget, &mut warn).unwrap();
        let c = ix.root().and_then(|r| ix.children(r).iter().find(|c| &c.id == b"txsm")).unwrap();
        let mut cx = Ctx {
            ix: &ix,
            p: layout::for_version(1100).unwrap(),
            blends: BlendRead::new(budget.limits, false),
            budget: &mut budget,
            warn: &mut warn,
            fill_chunks: HashMap::new(),
            outline_chunks: HashMap::new(),
            fills: HashMap::new(),
            outlines: HashMap::new(),
            heads: Heads::default(),
            bitmap_list: Vec::new(),
            bitmap_next: 0,
            bitmap_chunks: HashMap::new(),
            bitmaps: HashMap::new(),
            mono_shown: HashMap::new(),
            pattern_list: Vec::new().into_iter(),
            pattern_chunks: HashMap::new(),
            patterns: HashMap::new(),
            vectors: Vectors::default(),
            links: LinkTable::new(None),
            styles: Ok(Styles::default()),
            clips: HashMap::new(),
            clip_holds: HashMap::new(),
            open_clips: Vec::new(),
            clip_cut: false,
            own: HashMap::new(),
            trfds: HashMap::new(),
            texts: HashMap::new(),
            left_out: LeftOut::default(),
            dropped: 0,
            misplaced: 0,
            texts_kept: 0,
            texts_unkept: HashMap::new(),
            font_names: HashMap::new(),
            font_ids: HashMap::new(),
            json_fonts: HashMap::new(),
            font_chunks: Vec::new(),
            outline_eq: OutlineEq::default(),
        };
        TEXTS_PARSED.with(|count| count.set(0));
        for _ in 0..3 {
            assert_eq!(cx.txsm(c).err(), Some(text::Refused::Limit));
        }
        assert_eq!(TEXTS_PARSED.with(|count| count.get()), 1);
    }

    /// A `txsm` chunk that parses inside a clipped group is parsed once in a read, however many
    /// containers name the group; outside one its text is not kept.
    #[test]
    fn a_text_chunk_that_parses_in_a_clipped_group_is_parsed_once() {
        let t =
            crate::synth::TxText { frame: 1, artistic: true, on_path: false, frame_34: false, paras: vec![crate::synth::TxPara::plain(1, "four")] };
        let file = crate::synth::riff(1100, &[crate::synth::chunk(b"txsm", crate::synth::txsm(crate::synth::V(1100), &t))]);
        let mut budget = Budget::new(crate::Limits::default());
        let mut warn = Vec::new();
        let ix = crate::riff::Index::build(&file, None, &mut budget, &mut warn).unwrap();
        let c = ix.root().and_then(|r| ix.children(r).iter().find(|c| &c.id == b"txsm")).unwrap();
        let mut cx = Ctx {
            ix: &ix,
            p: layout::for_version(1100).unwrap(),
            blends: BlendRead::new(budget.limits, false),
            budget: &mut budget,
            warn: &mut warn,
            fill_chunks: HashMap::new(),
            outline_chunks: HashMap::new(),
            fills: HashMap::new(),
            outlines: HashMap::new(),
            heads: Heads::default(),
            bitmap_list: Vec::new(),
            bitmap_next: 0,
            bitmap_chunks: HashMap::new(),
            bitmaps: HashMap::new(),
            mono_shown: HashMap::new(),
            pattern_list: Vec::new().into_iter(),
            pattern_chunks: HashMap::new(),
            patterns: HashMap::new(),
            vectors: Vectors::default(),
            links: LinkTable::new(None),
            styles: Ok(Styles::default()),
            clips: HashMap::new(),
            clip_holds: HashMap::new(),
            open_clips: Vec::new(),
            clip_cut: false,
            own: HashMap::new(),
            trfds: HashMap::new(),
            left_out: LeftOut::default(),
            dropped: 0,
            misplaced: 0,
            texts: HashMap::new(),
            texts_kept: 0,
            texts_unkept: HashMap::new(),
            font_names: HashMap::new(),
            font_ids: HashMap::new(),
            json_fonts: HashMap::new(),
            font_chunks: Vec::new(),
            outline_eq: OutlineEq::default(),
        };
        TEXTS_PARSED.with(|count| count.set(0));
        assert!(cx.txsm(c).is_ok());
        assert!(cx.texts.is_empty());
        cx.open_clips.push(1);
        for _ in 0..3 {
            assert!(cx.txsm(c).is_ok());
        }
        assert_eq!(TEXTS_PARSED.with(|count| count.get()), 2);
        // Once the kept text no longer fits, the chunk is parsed again against what is left.
        let left = cx.budget.text_left();
        assert!(cx.budget.take_text(left - 1));
        assert_eq!(cx.txsm(c).err(), Some(text::Refused::Limit));
        assert_eq!(TEXTS_PARSED.with(|count| count.get()), 3);
        assert_eq!(cx.texts_kept, 0);
    }

    /// Past the parsed text a read keeps, a `txsm` chunk in a clipped group is parsed again for
    /// each object that names it and its text is not kept, but each parse is charged the chunk's
    /// frames, so the parses are bounded by the text limit, even for a chunk with no paragraphs.
    #[test]
    fn text_past_what_a_read_keeps_is_bounded() {
        for paras in [vec![crate::synth::TxPara::plain(1, "four")], Vec::new()] {
            text_past_what_a_read_keeps(paras);
        }
    }

    fn text_past_what_a_read_keeps(paras: Vec<crate::synth::TxPara>) {
        let t = crate::synth::TxText { frame: 1, artistic: true, on_path: false, frame_34: false, paras };
        let file = crate::synth::riff(1100, &[crate::synth::chunk(b"txsm", crate::synth::txsm(crate::synth::V(1100), &t))]);
        let limit = 40;
        let mut budget = Budget::new(crate::Limits { text: limit, ..crate::Limits::default() });
        let mut warn = Vec::new();
        let ix = crate::riff::Index::build(&file, None, &mut budget, &mut warn).unwrap();
        let c = ix.root().and_then(|r| ix.children(r).iter().find(|c| &c.id == b"txsm")).unwrap();
        let mut cx = Ctx {
            ix: &ix,
            p: layout::for_version(1100).unwrap(),
            blends: BlendRead::new(budget.limits, false),
            budget: &mut budget,
            warn: &mut warn,
            fill_chunks: HashMap::new(),
            outline_chunks: HashMap::new(),
            fills: HashMap::new(),
            outlines: HashMap::new(),
            heads: Heads::default(),
            bitmap_list: Vec::new(),
            bitmap_next: 0,
            bitmap_chunks: HashMap::new(),
            bitmaps: HashMap::new(),
            mono_shown: HashMap::new(),
            pattern_list: Vec::new().into_iter(),
            pattern_chunks: HashMap::new(),
            patterns: HashMap::new(),
            vectors: Vectors::default(),
            links: LinkTable::new(None),
            styles: Ok(Styles::default()),
            clips: HashMap::new(),
            clip_holds: HashMap::new(),
            open_clips: vec![1],
            clip_cut: false,
            own: HashMap::new(),
            trfds: HashMap::new(),
            left_out: LeftOut::default(),
            dropped: 0,
            misplaced: 0,
            texts: HashMap::new(),
            texts_kept: MAX_TEXT_KEPT,
            texts_unkept: HashMap::new(),
            font_names: HashMap::new(),
            font_ids: HashMap::new(),
            json_fonts: HashMap::new(),
            font_chunks: Vec::new(),
            outline_eq: OutlineEq::default(),
        };
        TEXTS_PARSED.with(|count| count.set(0));
        for _ in 0..3 {
            assert!(cx.txsm(c).is_ok());
        }
        assert!(cx.texts.is_empty());
        assert_eq!(TEXTS_PARSED.with(|count| count.get()), 3);
        assert!(cx.budget.text_left() < limit);
        // However many objects name the chunk, the parses stop once the text limit is used up,
        // and the objects after that are refused at the limit without parsing it.
        let reads = 10 * limit;
        let refused = (0..reads).filter(|_| cx.txsm(c).err() == Some(text::Refused::Limit)).count();
        let parsed = TEXTS_PARSED.with(|count| count.get());
        assert!(refused > 0);
        assert!(parsed <= limit + 1, "{parsed} parses for a limit of {limit}");
        assert!(cx.txsm(c).is_err());
        assert_eq!(TEXTS_PARSED.with(|count| count.get()), parsed);
    }

    /// Runs in one font share one copy of its name, however often the size between them changes.
    #[test]
    fn runs_share_their_font_name() {
        let file = crate::synth::riff(1200, &[]);
        let mut budget = Budget::new(crate::Limits::default());
        let mut warn = Vec::new();
        let ix = crate::riff::Index::build(&file, None, &mut budget, &mut warn).unwrap();
        let name: Arc<str> = "Arial".into();
        let mut cx = Ctx {
            ix: &ix,
            p: layout::for_version(1200).unwrap(),
            blends: BlendRead::new(budget.limits, false),
            budget: &mut budget,
            warn: &mut warn,
            fill_chunks: HashMap::new(),
            outline_chunks: HashMap::new(),
            fills: HashMap::new(),
            outlines: HashMap::new(),
            heads: Heads::default(),
            bitmap_list: Vec::new(),
            bitmap_next: 0,
            font_chunks: Vec::new(),
            bitmap_chunks: HashMap::new(),
            bitmaps: HashMap::new(),
            mono_shown: HashMap::new(),
            pattern_list: Vec::new().into_iter(),
            pattern_chunks: HashMap::new(),
            patterns: HashMap::new(),
            vectors: Vectors::default(),
            links: LinkTable::new(None),
            styles: Ok(Styles::default()),
            clips: HashMap::new(),
            clip_holds: HashMap::new(),
            open_clips: Vec::new(),
            clip_cut: false,
            own: HashMap::new(),
            trfds: HashMap::new(),
            texts: HashMap::new(),
            left_out: LeftOut::default(),
            dropped: 0,
            misplaced: 0,
            texts_kept: 0,
            texts_unkept: HashMap::new(),
            font_names: HashMap::from([((2, 0), name.clone())]),
            font_ids: HashMap::from([(2, name.clone())]),
            json_fonts: HashMap::new(),
            outline_eq: OutlineEq::default(),
        };
        let style = |size| text::CharStyle { font: Some((2, 0)), size: Some(size), ..text::CharStyle::default() };
        let para = text::Para {
            style: 0,
            styles: vec![style(10.0), style(20.0)],
            chars: (0..4).flat_map(|_| [(0, text::Unit::Byte(b'a')), (1, text::Unit::Byte(b'b'))]).collect(),
        };
        let paragraph = cx.paragraph(&para, None, None);
        assert_eq!(paragraph.runs.len(), 8);
        assert!(paragraph.runs.iter().all(|r| r.font.as_ref().is_some_and(|f| Arc::ptr_eq(f, &name))));
    }

    /// The style table of a [`crate::synth::stlt_text`] without styles reads.
    #[test]
    fn an_empty_text_style_table_reads() {
        let crate::synth::Node::Chunk(_, data) = crate::synth::stlt_text(crate::synth::V(1100), &[], &[], &[], &[]) else {
            panic!("not a chunk");
        };
        let mut budget = Budget::new(crate::Limits::default());
        assert!(matches!(Styles::read(&data[4..], 1100, &mut budget), Ok(Some(_))));
    }

    /// Styles sharing an object outline copy its dashes once, and none after the budget is spent.
    #[test]
    fn paragraph_copies_shared_outline_dashes_only_for_output() {
        use crate::model::{Cap, Join};
        let file = crate::synth::riff(1200, &[]);
        let mut budget = Budget::new(crate::Limits { dashes: 65_535, ..crate::Limits::default() });
        let mut warn = Vec::new();
        let ix = crate::riff::Index::build(&file, None, &mut budget, &mut warn).unwrap();
        let mut cx = Ctx {
            ix: &ix,
            p: layout::for_version(1200).unwrap(),
            blends: BlendRead::new(budget.limits, false),
            budget: &mut budget,
            warn: &mut warn,
            fill_chunks: HashMap::new(),
            outline_chunks: HashMap::new(),
            fills: HashMap::new(),
            outlines: HashMap::new(),
            heads: Heads::default(),
            bitmap_list: Vec::new(),
            bitmap_next: 0,
            bitmap_chunks: HashMap::new(),
            bitmaps: HashMap::new(),
            mono_shown: HashMap::new(),
            pattern_list: Vec::new().into_iter(),
            pattern_chunks: HashMap::new(),
            patterns: HashMap::new(),
            vectors: Vectors::default(),
            links: LinkTable::new(None),
            styles: Ok(Styles::default()),
            clips: HashMap::new(),
            clip_holds: HashMap::new(),
            open_clips: Vec::new(),
            clip_cut: false,
            own: HashMap::new(),
            trfds: HashMap::new(),
            texts: HashMap::new(),
            left_out: LeftOut::default(),
            dropped: 0,
            misplaced: 0,
            texts_kept: 0,
            texts_unkept: HashMap::new(),
            font_names: HashMap::new(),
            font_ids: HashMap::new(),
            json_fonts: HashMap::new(),
            font_chunks: Vec::new(),
            outline_eq: OutlineEq::default(),
        };
        let outline = Rc::new(Outline {
            width: 1.0,
            color: Color::Gray(0.0),
            cap: Cap::Round,
            join: Join::Bevel,
            dashes: vec![1.0; 65_535],
            behind_fill: false,
            scale_with: true,
        });
        let para = text::Para {
            style: 0,
            styles: vec![text::CharStyle::default(); 128],
            chars: (0..128).map(|style| (style, text::Unit::Byte(b'a'))).collect(),
        };
        DASHES_COPIED.with(|count| count.set(0));
        let paragraph = cx.paragraph(&para, None, Some(&outline));
        assert_eq!(paragraph.runs.len(), 1);
        assert_eq!(paragraph.runs[0].text, "a".repeat(128));
        assert_eq!(paragraph.runs[0].outline.as_ref(), Some(outline.as_ref()));
        assert_eq!(DASHES_COPIED.with(|count| count.get()), outline.dashes.len());
        assert_eq!(cx.budget.dashes_left(), 0);
        assert!(cx.warn.is_empty());

        let paragraph = cx.paragraph(&para, None, Some(&outline));
        assert_eq!(paragraph.runs.len(), 1);
        assert_eq!(paragraph.runs[0].text, "a".repeat(128));
        assert!(paragraph.runs[0].outline.as_ref().unwrap().dashes.is_empty());
        assert_eq!(DASHES_COPIED.with(|count| count.get()), outline.dashes.len());
        assert_eq!(*cx.warn, [Warning::TooDeep]);
    }

    /// Run construction spends dashes immediately, while joining matching characters spends none.
    /// A later run refused at the limit keeps the outline's other properties and no dashes.
    #[test]
    fn new_text_runs_take_dashes_before_the_paragraph_is_finished() {
        use crate::model::{Cap, Join};
        let mut budget = Budget::new(crate::Limits { dashes: 2, ..crate::Limits::default() });
        let mut warn = Vec::new();
        let mut runs = Vec::new();
        let mut source = None;
        let mut look = Look {
            font: None,
            size: Some(10.0),
            weight: 400,
            italic: false,
            fill: None,
            outline: Some(Rc::new(Outline {
                width: 1.0,
                color: Color::Gray(0.0),
                cap: Cap::Round,
                join: Join::Bevel,
                dashes: vec![3.0, 1.0],
                behind_fill: true,
                scale_with: true,
            })),
        };
        let mut units = vec![u16::from(b'a')];
        flush(&mut runs, &mut source, &mut units, Some(&look), &mut budget, &mut warn);
        assert!(units.is_empty());
        assert_eq!(budget.dashes_left(), 0);
        assert_eq!(runs[0].outline.as_ref(), look.outline.as_deref());
        units.push(u16::from(b'b'));
        flush(&mut runs, &mut source, &mut units, Some(&look), &mut budget, &mut warn);
        assert_eq!(runs[0].text, "ab");
        assert!(warn.is_empty());
        look.size = Some(20.0);
        units.push(u16::from(b'c'));
        flush(&mut runs, &mut source, &mut units, Some(&look), &mut budget, &mut warn);
        let mut solid = look.outline.as_deref().unwrap().clone();
        solid.dashes.clear();
        assert_eq!(runs[1].outline, Some(solid));
        assert_eq!(warn, [Warning::TooDeep]);
        assert!(!look.outline.as_ref().unwrap().dashes.is_empty());
    }

    #[test]
    fn layer_flags_name_the_kinds() {
        assert_eq!(layer_kind([0, 0, 0, 0x98], true), LayerKind::Drawing);
        assert_eq!(layer_kind([0x0a, 0, 0, 0x98], true), LayerKind::Guides);
        assert_eq!(layer_kind([0x02, 1, 1, 0x98], true), LayerKind::Guides);
        assert_eq!(layer_kind([0x08, 0, 1, 0x98], true), LayerKind::Desktop);
        assert_eq!(layer_kind([0, 1, 1, 0x98], true), LayerKind::Desktop);
        assert_eq!(layer_kind([0x1a, 0, 1, 0x98], true), LayerKind::Grid);
        assert_eq!(layer_kind([0x12, 0, 1, 0x98], true), LayerKind::Grid);
        // From version 14 the master page flags its layers by byte 0 alone.
        assert_eq!(layer_kind([0x0a, 0, 1, 0x98], false), LayerKind::Guides);
        assert_eq!(layer_kind([0x08, 0, 1, 0x98], false), LayerKind::Desktop);
        assert_eq!(layer_kind([0x5a, 1, 1, 0x98], false), LayerKind::Grid);
        assert_eq!(layer_kind([0x02, 1, 1, 0x98], false), LayerKind::Drawing);
        assert_eq!(layer_kind([0, 1, 1, 0x98], false), LayerKind::Drawing);
        // Drawing layers flagged 0x10, 0x08, 0x18, 0x40 and 0x58 with byte 2 clear, as sample
        // files flag them, and desktop and guides layers with bit 0x40 or 0x10 set.
        for f in [[0x10, 0, 0, 0x98], [0x08, 1, 0, 0x98], [0x18, 1, 0, 0x98], [0x40, 0, 0, 0x98], [0x58, 1, 0, 0x98]] {
            assert_eq!(layer_kind(f, true), LayerKind::Drawing, "{f:?}");
            assert_eq!(layer_kind(f, false), LayerKind::Drawing, "{f:?}");
        }
        assert_eq!(layer_kind([0x18, 0, 1, 0x98], true), LayerKind::Desktop);
        assert_eq!(layer_kind([0x48, 0, 1, 0x98], false), LayerKind::Desktop);
        assert_eq!(layer_kind([0x4a, 1, 1, 0x98], true), LayerKind::Guides);
    }

    /// An outline record refused at the dash limit keeps no dashes in the cache, so the shapes
    /// that use it later copy none.
    #[test]
    fn an_outline_past_the_dash_limit_keeps_no_dashes() {
        let v = crate::synth::V(1100);
        let pen = crate::synth::Pen { line_type: 4, width: 1.0, cap: 0, join: 0 };
        let record = v.outline(1, pen, &crate::synth::color(5, [0, 0, 0, 255]), &[3, 1, 3]);
        let file = crate::synth::riff(1100, &[crate::synth::chunk(b"outl", record)]);
        let mut budget = Budget::new(crate::Limits { dashes: 4, ..crate::Limits::default() });
        let mut warn = Vec::new();
        let ix = crate::riff::Index::build(&file, None, &mut budget, &mut warn).unwrap();
        let outline = &ix.children(ix.root().unwrap())[0];
        let mut cx = Ctx {
            ix: &ix,
            p: layout::for_version(1100).unwrap(),
            blends: BlendRead::new(budget.limits, false),
            budget: &mut budget,
            warn: &mut warn,
            fill_chunks: HashMap::new(),
            outline_chunks: HashMap::from([(1, outline)]),
            fills: HashMap::new(),
            outlines: HashMap::new(),
            heads: Heads::default(),
            bitmap_list: Vec::new(),
            bitmap_next: 0,
            bitmap_chunks: HashMap::new(),
            bitmaps: HashMap::new(),
            mono_shown: HashMap::new(),
            pattern_list: Vec::new().into_iter(),
            pattern_chunks: HashMap::new(),
            patterns: HashMap::new(),
            vectors: Vectors::default(),
            links: LinkTable::new(None),
            styles: Ok(Styles::default()),
            clips: HashMap::new(),
            clip_holds: HashMap::new(),
            open_clips: Vec::new(),
            clip_cut: false,
            own: HashMap::new(),
            trfds: HashMap::new(),
            left_out: LeftOut::default(),
            dropped: 0,
            misplaced: 0,
            texts: HashMap::new(),
            texts_kept: 0,
            texts_unkept: HashMap::new(),
            font_names: HashMap::new(),
            font_ids: HashMap::new(),
            json_fonts: HashMap::new(),
            font_chunks: Vec::new(),
            outline_eq: OutlineEq::default(),
        };
        assert_eq!(cx.outline(1).map(|o| o.dashes.len()), Some(3));
        for _ in 0..3 {
            assert_eq!(cx.outline(1).map(|o| o.dashes.len()), Some(0));
            assert_eq!(cx.outlines.get(&1).and_then(|o| o.as_ref()).map(|o| o.dashes.len()), Some(0));
        }
        assert_eq!(*cx.warn, vec![Warning::TooDeep]);
    }
}
