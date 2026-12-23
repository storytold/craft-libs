//! The transparency flattener: transparent art becomes opaque fills that print the same.
//!
//! Items split into transitive groups of overlapping items ([`geom::transparent_groups`]). Groups
//! without transparency come back unchanged, so their text stays live. The items of the other
//! groups are cut into planar regions ([`geom::regions`]); the same paints cover all of a region,
//! so one composited color is exact for it. Colors composite as ink vectors, one subtractive value
//! per ink of the list's [`InkSet`], process and spot inks alike (ISO 32000-2 §11.3). Overprint
//! applies per ink while compositing (§11.7.4, `CompatibleOverprint`), never through blend modes or
//! knockout groups. Regions a gradient, image or soft mask reaches have no single color: they are
//! listed in [`Flattened::complex`] for the raster step.
//!
//! Overprint after flattening: a region fill has nothing under it, and its color already holds
//! every plate's result, so it does not overprint. The exception keeps a paint as it was: where a
//! region's color equals its top paint painted alone, the fill takes that paint's color and
//! overprint attributes, which print the same over paper. Kept items keep their attributes, since
//! what they overprint is still under them.
//!
//! Ported from VectorCraft (MIT OR Apache-2.0) at commit c2b15982: `Composer`, `region_fill` and
//! the raster/vector balance (`rasterize_all`) in `crates/engine/src/cmd/flatten.rs`, and the
//! blend formulas in `crates/color/src/blend.rs`. VectorCraft composites RGB or CMY+K planes;
//! here each ink is a plane, and groups follow the §11.4 formulas.

use std::collections::{BTreeMap, HashMap};
use std::ops::Range;

use kurbo::{BezPath, Rect, Shape as _};

use super::geom::{self, ClipPath, GeomError, Shape};
use super::notes::PageNotes;
use super::policy::{Around, Cut, FillTrace, ItemTrace, Leaf, ListTrace, Piece, RegionTrace, Trace};
use super::{BlendMode, DisplayList, FillItem, FillRule, GroupItem, Item, Paint};
use crate::ink::{InkColor, InkId, InkSet, Overprint, Process};
use crate::plates::Blending;

/// How [`flatten`] cuts transparent art.
///
/// `FlattenOptions` can be initialized with its three fields:
///
/// ```
/// use craft_prepress::flatten::FlattenOptions;
/// let options = FlattenOptions { sliver: 0.01, max_regions: 5000, raster_dpi: 300.0 };
/// ```
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FlattenOptions {
    /// Regions narrower than this (in points) are dropped ([`geom::regions_with`]).
    pub sliver: f64,
    /// A group that cuts into more regions than this goes to [`Flattened::complex`] whole,
    /// as VectorCraft's raster/vector balance rasterizes it.
    pub max_regions: usize,
    /// The resolution complex regions are rasterized at ([`raster`](super::raster)).
    pub raster_dpi: f32,
}

impl Default for FlattenOptions {
    fn default() -> Self {
        // VectorCraft's medium preset (balance 75) allows 10^(75/20), about 5600 regions.
        Self { sliver: geom::DEFAULT_SLIVER, max_regions: 5000, raster_dpi: 300.0 }
    }
}

/// These limits bound each region sweep used by [`flatten_with_limits`]. The PDF entry points
/// with explicit limits also apply them to each even-odd path rebuild during page reading.
/// A stopped rebuild retains the original path and fill rule.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FlattenSweepLimits {
    /// The region sweep of one group stops after this many work units. The group then goes to
    /// [`Flattened::complex`] whole as [`ComplexReason::Degenerate`]. The default is
    /// [`geom::DEFAULT_MAX_SWEEP_WORK`].
    pub max_sweep_work: u64,
    /// The region sweep of one group stops before holding more than this many output units.
    /// The group then goes to [`Flattened::complex`] whole as [`ComplexReason::Degenerate`].
    /// The default is [`geom::DEFAULT_MAX_TOPOLOGY_UNITS`].
    pub max_sweep_units: usize,
}

impl Default for FlattenSweepLimits {
    fn default() -> Self {
        Self { max_sweep_work: geom::DEFAULT_MAX_SWEEP_WORK, max_sweep_units: geom::DEFAULT_MAX_TOPOLOGY_UNITS }
    }
}

/// A page with no transparency left.
#[derive(Clone, Debug, PartialEq)]
pub struct Flattened {
    /// Kept items and region fills, in painting order. No group in it is transparent.
    pub items: Vec<Item>,
    /// Areas left for rasterizing, each disjoint from every item but those it paints before.
    pub complex: Vec<ComplexRegion>,
    /// What the flattening did.
    pub report: FlattenReport,
}

/// An area without one flat color.
#[derive(Clone, Debug, PartialEq)]
pub struct ComplexRegion {
    /// The area, nonzero rule.
    pub path: BezPath,
    /// Indices into [`DisplayList::items`] of the top-level items painting in the area, in
    /// painting order. Rendered alone and clipped to `path`, they give its look.
    pub items: Vec<usize>,
    /// Paints before [`Flattened::items`]`[at]` (after all of them when `at` is their count).
    pub at: usize,
    /// Set when the region is a whole group ([`FlattenReport::complex_groups`]).
    pub whole: Option<ComplexReason>,
}

/// What [`flatten`] did.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct FlattenReport {
    /// Top-level items returned unchanged.
    pub kept: usize,
    /// Top-level items cut into regions.
    pub flattened: usize,
    /// Regions computed.
    pub regions: usize,
    /// Region fills written.
    pub fills: usize,
    /// Entries of [`Flattened::complex`].
    pub complex_regions: usize,
    /// Groups that went to [`Flattened::complex`] whole.
    pub complex_groups: Vec<ComplexGroup>,
}

/// A group of items rasterized whole.
#[derive(Clone, Debug, PartialEq)]
pub struct ComplexGroup {
    /// Indices into [`DisplayList::items`].
    pub items: Vec<usize>,
    /// Why the group went to the rasterizer.
    pub reason: ComplexReason,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
/// Why a group or region is rasterized instead of flattened.
pub enum ComplexReason {
    /// The region sweep failed ([`GeomError::Degenerate`]).
    Degenerate,
    /// More regions than [`FlattenOptions::max_regions`].
    TooManyRegions(usize),
    /// More path segments than [`MAX_GROUP_SEGMENTS`], so the arrangement was not built.
    TooManySegments(usize),
}

/// Path segments (shapes and clips together) a group may hold before it is rasterized whole
/// without building its arrangement, whose crossings grow with the square of the segment count.
pub const MAX_GROUP_SEGMENTS: usize = 200_000;

#[derive(Clone, Debug, PartialEq, thiserror::Error)]
#[non_exhaustive]
/// Why [`flatten`] failed.
pub enum FlattenError {
    #[error("a color names ink {0:?}, which is not in the list's ink set")]
    #[allow(missing_docs)]
    UnknownInk(InkId),
    #[error(transparent)]
    #[allow(missing_docs)]
    Geometry(#[from] GeomError),
}

/// `list` with its transparency flattened. Items that neither involve transparency nor overlap
/// an item that does come back unchanged, and so do opaque items with no transparency painted
/// above them where they paint.
pub fn flatten(list: &DisplayList, opts: &FlattenOptions) -> Result<Flattened, FlattenError> {
    flatten_with_limits(list, opts, &FlattenSweepLimits::default())
}

/// `flatten_with_limits` flattens `list` using `opts` and the region sweep `limits`.
pub fn flatten_with_limits(list: &DisplayList, opts: &FlattenOptions, limits: &FlattenSweepLimits) -> Result<Flattened, FlattenError> {
    flatten_cut(list, opts, &mut Cut::new(*limits, &PageNotes::default()))
}

/// [`flatten_with_limits`] with what [`prepare`](super::policy::prepare) needs from the cutting.
pub(super) fn flatten_cut(list: &DisplayList, opts: &FlattenOptions, cut: &mut Cut<'_>) -> Result<Flattened, FlattenError> {
    let nan = Rect::new(f64::NAN, f64::NAN, f64::NAN, f64::NAN);
    let bounds: Vec<Rect> = list.items.iter().map(|i| bounds(i).unwrap_or(nan)).collect();
    let transparent: Vec<bool> = list.items.iter().map(is_transparent).collect();

    #[derive(Clone, Copy)]
    enum Plan {
        Keep,
        Drop,
        Emit(usize),
    }
    let groups = geom::transparent_groups(&bounds, &transparent);
    let mut plan = vec![Plan::Keep; list.items.len()];
    let mut members: Vec<Vec<usize>> = Vec::with_capacity(groups.len());
    for g in &groups {
        // Opaque items above the group's last transparent item paint over flat regions as they
        // would over the composited art, overprint included: they stay as they are.
        let Some(&last) = g.iter().rev().find(|&&i| transparent[i]) else { continue };
        let m: Vec<usize> = g.iter().copied().filter(|&i| i <= last).collect();
        for &i in &m {
            plan[i] = Plan::Drop;
        }
        plan[last] = Plan::Emit(members.len());
        members.push(m);
    }

    let mut out = Flattened { items: Vec::new(), complex: Vec::new(), report: FlattenReport::default() };
    cut.trace.list = (0..list.items.len()).map(|step| ListTrace { step, cut: false }).collect();
    for (i, item) in list.items.iter().enumerate() {
        match plan[i] {
            Plan::Keep => {
                out.items.push(without_groups(item));
                cut.trace.items.push(ItemTrace::Kept);
                out.report.kept += 1;
            }
            Plan::Drop => {}
            Plan::Emit(g) => flatten_group(list, &members[g], &bounds, &transparent, opts, cut, &mut out)?,
        }
    }
    out.report.complex_regions = out.complex.len();
    Ok(out)
}

fn flatten_group(
    list: &DisplayList,
    members: &[usize],
    bounds: &[Rect],
    transparent: &[bool],
    opts: &FlattenOptions,
    cut: &mut Cut<'_>,
    out: &mut Flattened,
) -> Result<(), FlattenError> {
    let limits = cut.limits;
    let step = members.last().copied().unwrap_or_default();
    for &i in members {
        cut.trace.list[i] = ListTrace { step, cut: true };
    }
    let mut b = Builder::new(&list.inks, cut.notes);
    let mut nodes = Vec::new();
    for &i in members {
        b.top = i;
        if let Some(n) = b.node(&list.items[i], Around::default())? {
            nodes.push(n);
        }
    }
    let whole = |out: &mut Flattened, trace: &mut Trace, path: BezPath, reason, piece| {
        trace.complex.push(RegionTrace { step, piece });
        out.complex.push(ComplexRegion { path, items: members.to_vec(), at: out.items.len(), whole: Some(reason) });
        out.report.complex_groups.push(ComplexGroup { items: members.to_vec(), reason });
    };
    let segments =
        b.shapes.iter().map(|s| s.path.elements().len()).chain(b.clips.iter().map(|c| c.path.elements().len())).fold(0_usize, usize::saturating_add);
    if segments > MAX_GROUP_SEGMENTS {
        geom::check_finite(&b.shapes, &b.clips)?;
        let mut path = BezPath::new();
        for &i in members {
            if !bounds[i].is_nan() {
                path.extend(bounds[i].abs().path_elements(0.1));
            }
        }
        whole(out, &mut cut.trace, path, ComplexReason::TooManySegments(segments), Piece::of(&b.leaves));
        out.report.flattened += members.len();
        return Ok(());
    }
    let regions = match geom::regions_with_limits(&b.shapes, &b.clips, opts.sliver, limits.max_sweep_work, limits.max_sweep_units) {
        Ok(r) => r,
        Err(GeomError::Degenerate) => {
            // Each member's box is clear of every other group's items.
            let mut path = BezPath::new();
            for &i in members {
                if !bounds[i].is_nan() {
                    path.extend(bounds[i].abs().path_elements(0.1));
                }
            }
            whole(out, &mut cut.trace, path, ComplexReason::Degenerate, Piece::of(&b.leaves));
            out.report.flattened += members.len();
            return Ok(());
        }
        Err(e) => return Err(e.into()),
    };
    out.report.regions += regions.len();
    if regions.len() > opts.max_regions {
        let mut path = BezPath::new();
        for r in &regions {
            path.extend(r.path.iter());
        }
        let piece = shown_somewhere(&nodes, &b, &regions, MAX_SHOWN_WORK);
        whole(out, &mut cut.trace, path, ComplexReason::TooManyRegions(regions.len()), piece);
        out.report.flattened += members.len();
        return Ok(());
    }

    // Members drawn as they are, over the region fills of the others: opaque, with only kept
    // members above them wherever they paint. Painting them in order over the composite of what
    // is under them gives the same page, and text among them stays live text.
    let kept = kept_members(members, transparent, &b.owners, &regions);
    let is_kept = |s: usize| kept.binary_search(&b.owners[s]).is_ok();

    // A region's look depends only on its visible sources: the last one that covers what is
    // under it ([`Builder::covers`]) and those above it. Regions with the same visible sources
    // are one area of one look, so they are written as one: art hidden under an opaque fill
    // must not cut it into pieces, whose edges anti-aliasing viewers show (vectorcraft#2161).
    let mut by_visible: HashMap<Vec<usize>, BezPath> = HashMap::new();
    let mut order = Vec::new();
    for r in regions {
        // Kept members come last in a region's sources. The fill is the look of what is under
        // them, also where one covers it: the region then joins its neighbors of that look
        // instead of leaving a hole whose edge anti-aliasing viewers show.
        let below = r.sources.iter().position(|&s| is_kept(s)).unwrap_or(r.sources.len());
        if below == 0 {
            continue;
        }
        let sources = &r.sources[..below];
        let from = sources.iter().rposition(|&s| b.covers[s]).unwrap_or(0);
        let visible = sources[from..].to_vec();
        let path = oriented(r.path);
        match by_visible.get_mut(&visible) {
            Some(p) => p.extend(path),
            None => {
                order.push(visible.clone());
                by_visible.insert(visible, path);
            }
        }
    }

    let mut complex = Vec::new();
    let mut fills: Vec<(Option<usize>, FillItem, FillTrace)> = Vec::new();
    for sources in order {
        let Some(path) = by_visible.remove(&sources) else { continue };
        let r = geom::Region { path, area: 0.0, sources };
        let c = Composer { sources: &r.sources, paints: &b.paints, blending: cut.blending };
        let shown = |by| Piece::of(c.shown(&nodes, by, &b.leaves).iter().filter_map(|&s| b.leaves.get(s)));
        let piece = shown(MadeBy::Plates);
        if r.sources.iter().any(|&s| b.paints[s].is_none()) {
            let mut items: Vec<usize> = r.sources.iter().map(|&s| b.owners[s]).collect();
            items.dedup();
            complex.push((ComplexRegion { path: r.path, items, at: 0, whole: None }, RegionTrace { step, piece }));
            continue;
        }
        if nodes.iter().fold(0.0, |a, n| union(a, c.alpha(n))) < 0.5 / 255.0 {
            continue;
        }
        // The page starts as paper, no ink and opaque, or as an empty group that goes onto the
        // paper when it is finished.
        let isolated = cut.blending == Blending::PageGroup;
        let start = Px { c: vec![0.0; list.inks.len()], a: if isolated { 0.0 } else { 1.0 } };
        let mut px = nodes.iter().fold(start, |acc, n| c.draw(n, acc));
        if isolated {
            px.c.iter_mut().for_each(|v| *v *= px.a);
        }
        let top = r.sources.last().and_then(|&s| b.paints[s].as_ref());
        let (color, overprint) = match top {
            Some(t) if px.c.iter().zip(&t.value).all(|(a, b)| (a - b).abs() < 1e-4) => (t.color.clone(), t.overprint),
            _ => (ink_color(&px.c, &list.inks), Overprint::default()),
        };
        let tag = r.sources.iter().rev().find_map(|&s| b.tags[s]);
        // Compositing here hides all that plates hide, and more.
        let overlap = piece.overlap && shown(MadeBy::Compositing).overlap;
        let trace = FillTrace { overlap, piece };
        fills.push((tag, FillItem { path: r.path, rule: FillRule::NonZero, paint: Paint::Solid(color), overprint }, trace));
    }
    // Region fills are disjoint and nothing else of the page is under them, so they can be
    // reordered: those showing tagged text go into one plain group per text.
    out.report.fills += fills.len();
    let mut tagged: Vec<(Vec<Item>, Vec<FillTrace>)> = vec![Default::default(); b.texts.len()];
    for (tag, fill, trace) in fills {
        match tag.and_then(|t| tagged.get_mut(t)) {
            Some((children, traces)) => {
                children.push(Item::Fill(fill));
                traces.push(trace);
            }
            None => {
                out.items.push(Item::Fill(fill));
                cut.trace.items.push(ItemTrace::Fills(vec![trace]));
            }
        }
    }
    for (text, (children, traces)) in b.texts.into_iter().zip(tagged).filter(|(_, (c, _))| !c.is_empty()) {
        cut.trace.items.push(ItemTrace::Fills(traces));
        out.items.push(Item::Group(GroupItem {
            opacity: 1.0,
            blend: BlendMode::Normal,
            isolated: false,
            knockout: false,
            clip: None,
            clip_rule: FillRule::NonZero,
            mask: None,
            actual_text: Some(text),
            children,
        }));
    }
    let at = out.items.len();
    let mut classes = BTreeMap::new();
    for region in complex {
        classes.entry(cut.class(&region.1)).or_insert_with(Vec::new).push(region);
    }
    for (region, trace) in classes.into_values().flat_map(merge_touching) {
        out.complex.push(ComplexRegion { at, ..region });
        cut.trace.complex.push(trace);
    }
    for &i in &kept {
        cut.trace.list[i].cut = false;
        out.items.push(without_groups(&list.items[i]));
        cut.trace.items.push(ItemTrace::Kept);
    }
    out.report.kept += kept.len();
    out.report.flattened += members.len() - kept.len();
    Ok(())
}

/// The most work [`shown_somewhere`] does for a group.
const MAX_SHOWN_WORK: usize = 100_000_000;

/// What shows of a group in at least one of its `regions`, for one picture of all of it. Every
/// shape counts when that takes more than `work`, in regions times shapes.
fn shown_somewhere(nodes: &[Node], b: &Builder<'_>, regions: &[geom::Region], work: usize) -> Piece {
    if regions.len().saturating_mul(b.leaves.len()) > work {
        return Piece::of(&b.leaves);
    }
    let mut shows = vec![false; b.leaves.len()];
    for r in regions {
        let c = Composer { sources: &r.sources, paints: &b.paints, blending: Blending::default() };
        c.shown(nodes, MadeBy::Plates, &b.leaves).into_iter().for_each(|s| shows[s] = true);
    }
    Piece::of(b.leaves.iter().zip(shows).filter(|(_, shows)| *shows).map(|(leaf, _)| leaf))
}

/// The members of a group that can be drawn as they are ([`flatten_group`]), ascending: not
/// transparent, and in every region a member's shapes are in, only kept members are above it.
fn kept_members(members: &[usize], transparent: &[bool], owners: &[usize], regions: &[geom::Region]) -> Vec<usize> {
    let mut regions_of: HashMap<usize, Vec<usize>> = HashMap::new();
    for (r, region) in regions.iter().enumerate() {
        let mut last = None;
        for &s in &region.sources {
            let o = owners[s];
            if last != Some(o) {
                regions_of.entry(o).or_default().push(r);
                last = Some(o);
            }
        }
    }
    // From the top down, so that a member's decision sees every member above it decided.
    // `clear[r]`: every member decided so far that is in region `r` is kept.
    let mut clear = vec![true; regions.len()];
    let mut kept = Vec::new();
    for &m in members.iter().rev() {
        let rs = regions_of.get(&m).map_or(&[][..], Vec::as_slice);
        let keep = !transparent[m] && rs.iter().all(|&r| clear[r]);
        if keep {
            kept.push(m);
        } else {
            for &r in rs {
                clear[r] = false;
            }
        }
    }
    kept.reverse();
    kept
}

/// `path` with its subpaths reversed when its signed area is negative. Faces of one look are
/// written as one path; with one orientation, their shared edges cancel in an anti-aliasing
/// rasterizer's coverage instead of leaving a seam.
fn oriented(path: BezPath) -> BezPath {
    if path.area() < 0.0 { path.reverse_subpaths() } else { path }
}

/// Complex regions whose boxes touch, merged, so that one image spans their shared edges. A
/// merged region lists the items of all its parts: an item paints nothing in a part that
/// doesn't list it, so rendering it there changes nothing.
fn merge_touching(regions: Vec<(ComplexRegion, RegionTrace)>) -> Vec<(ComplexRegion, RegionTrace)> {
    if regions.len() < 2 {
        return regions;
    }
    let boxes: Vec<Rect> = regions.iter().map(|(r, _)| r.path.bounding_box().inflate(1e-6, 1e-6)).collect();
    geom::overlap_groups(&boxes)
        .into_iter()
        .map(|g| {
            let (mut path, mut items) = (BezPath::new(), Vec::new());
            let mut trace = RegionTrace { step: 0, piece: Piece::default() };
            for i in g {
                let (region, from) = &regions[i];
                path.extend(region.path.iter());
                items.extend_from_slice(&region.items);
                trace.step = from.step;
                trace.piece.join(&from.piece);
            }
            items.sort_unstable();
            items.dedup();
            (ComplexRegion { path, items, at: 0, whole: None }, trace)
        })
        .collect()
}

/// Composited ink values as a color: the inks with ink on them, or no ink on the process plates.
fn ink_color(c: &[f32], inks: &InkSet) -> InkColor {
    let mut tints: Vec<(InkId, f32)> = inks.iter().zip(c).map(|((id, _), v)| (id, unit(*v))).filter(|(_, v)| *v > 1e-6).collect();
    if tints.is_empty() {
        tints = Process::ALL.iter().map(|p| (InkId::process(*p), 0.0)).collect();
    }
    InkColor::Tints(tints)
}

pub(super) fn bounds(item: &Item) -> Option<Rect> {
    let path = |p: &BezPath| (!p.elements().is_empty()).then(|| p.bounding_box());
    match item {
        Item::Fill(f) => path(&f.path),
        Item::Text(t) => path(&t.outlines),
        Item::Image(im) => Some(im.transform.transform_rect_bbox(Rect::new(0.0, 0.0, 1.0, 1.0))),
        Item::Group(g) => {
            let inner = g.children.iter().filter_map(bounds).reduce(|a, b| a.union(b))?;
            match g.clip.as_ref().and_then(path) {
                Some(clip) => Some(inner.intersect(clip)),
                None if g.clip.is_some() => None,
                None => Some(inner),
            }
        }
    }
}

/// Whether `item` paints differently composited than painted opaquely in order.
fn is_transparent(item: &Item) -> bool {
    match item {
        Item::Fill(_) | Item::Text(_) => false,
        Item::Image(im) => im.smask.is_some(),
        Item::Group(g) => {
            g.opacity < 1.0
                || g.blend != BlendMode::Normal
                || g.mask.is_some()
                || ((g.isolated || g.knockout) && g.children.iter().any(overprints))
                || g.children.iter().any(is_transparent)
        }
    }
}

/// A kept item with its isolated and knockout groups made plain groups: without transparency
/// inside ([`is_transparent`]), they paint the same, and a flattened page has no transparency
/// groups.
fn without_groups(item: &Item) -> Item {
    match item {
        Item::Group(g) => {
            Item::Group(GroupItem { isolated: false, knockout: false, children: g.children.iter().map(without_groups).collect(), ..g.clone() })
        }
        other => other.clone(),
    }
}

fn overprints(item: &Item) -> bool {
    match item {
        Item::Fill(f) => f.overprint.fill,
        Item::Text(t) => t.overprint.fill,
        Item::Image(im) => im.overprint.fill,
        Item::Group(g) => g.children.iter().any(overprints),
    }
}

/// A flat paint as the compositor uses it.
#[derive(Debug)]
struct Source {
    /// One value per ink, `0.0..=1.0`; unnamed inks 0.
    value: Vec<f32>,
    /// With overprint: which inks the paint names. `None` when it names all of them.
    named: Option<Vec<bool>>,
    color: InkColor,
    overprint: Overprint,
}

impl Source {
    /// Fills, outlined strokes included, overprint by `overprint.fill`. An overprinting paint
    /// names the inks it lists; with nonzero overprint mode a process-only color (DeviceCMYK)
    /// leaves out its zero components too. `None` for the `None` colorant, which paints nothing.
    fn new(color: &InkColor, overprint: Overprint, inks: &InkSet) -> Result<Option<Self>, FlattenError> {
        let n = inks.len();
        let (value, named) = match color {
            InkColor::None => return Ok(None),
            InkColor::All(t) => (vec![unit(*t); n], vec![true; n]),
            InkColor::Tints(tints) => {
                let (mut value, mut named) = (vec![0.0; n], vec![false; n]);
                for &(id, t) in tints {
                    let (v, k) = value.get_mut(id.index()).zip(named.get_mut(id.index())).ok_or(FlattenError::UnknownInk(id))?;
                    *v = 1.0 - (1.0 - *v) * (1.0 - unit(t));
                    *k = true;
                }
                if overprint.nonzero && color.as_cmyk().is_some() {
                    for (k, v) in named.iter_mut().zip(&value).take(4) {
                        *k &= *v > 0.0;
                    }
                }
                (value, named)
            }
        };
        let named = overprint.fill.then_some(named);
        Ok(Some(Self { value, named, color: color.clone(), overprint }))
    }
}

enum Node {
    /// A shape and its paint (`Builder::paints`).
    Leaf(usize),
    Group(GroupNode),
}

struct GroupNode {
    opacity: f32,
    blend: BlendMode,
    isolated: bool,
    knockout: bool,
    /// A soft mask acts on the finished group.
    masked: bool,
    /// [`is_plain`].
    plain: bool,
    /// The shapes of every leaf inside, which come in this range by construction.
    shapes: Range<usize>,
    children: Vec<Node>,
}

impl GroupNode {
    /// The children, with those of plain groups ([`is_plain`]) in their place, recursively.
    fn elements(self) -> Vec<Node> {
        let mut out = Vec::with_capacity(self.children.len());
        for c in self.children {
            match c {
                Node::Group(g) if g.plain => out.extend(g.elements()),
                n => out.push(n),
            }
        }
        out
    }
}

/// A group that only clips: it composites nothing of its own.
pub(super) fn is_plain(item: &Item) -> bool {
    matches!(item, Item::Group(g) if g.opacity >= 1.0 && g.blend == BlendMode::Normal && !g.isolated && !g.knockout && g.mask.is_none())
}

/// Turns items into the region sweep's shapes and the compositor's tree.
struct Builder<'a> {
    inks: &'a InkSet,
    notes: &'a PageNotes,
    shapes: Vec<Shape>,
    clips: Vec<ClipPath>,
    clip_stack: Vec<usize>,
    /// Per shape: its flat paint, `None` for art without one (gradients, images, masked art).
    paints: Vec<Option<Source>>,
    /// Per shape: what it holds.
    leaves: Vec<Leaf>,
    /// Per shape: the top-level item it is part of.
    owners: Vec<usize>,
    top: usize,
    /// Per shape: the text it shows, an index into `texts`. The outermost source wins: a group's
    /// `actual_text`, else a text run's own text.
    tags: Vec<Option<usize>>,
    texts: Vec<String>,
    tag: Option<usize>,
    /// Per shape: it paints its color over whatever is under it, so nothing under it shows.
    covers: Vec<bool>,
    /// Every open group composites at full opacity with Normal blending.
    plain_path: bool,
    /// Some open group is a knockout group.
    knockout_path: bool,
}

impl<'a> Builder<'a> {
    fn new(inks: &'a InkSet, notes: &'a PageNotes) -> Self {
        Self {
            inks,
            notes,
            shapes: Vec::new(),
            clips: Vec::new(),
            clip_stack: Vec::new(),
            paints: Vec::new(),
            leaves: Vec::new(),
            owners: Vec::new(),
            top: 0,
            tags: Vec::new(),
            texts: Vec::new(),
            tag: None,
            covers: Vec::new(),
            plain_path: true,
            knockout_path: false,
        }
    }

    fn leaf(&mut self, path: BezPath, rule: FillRule, paint: Option<Source>, holds: Leaf) -> Option<Node> {
        if path.elements().is_empty() {
            return None;
        }
        self.shapes.push(Shape::new(path, rule).clipped(self.clip_stack.iter().copied()));
        // An opaque paint without overprint in groups that composite it unchanged (an isolated
        // group too: the paint replaces its backdrop either way). Not in a knockout group: a later
        // element there composites over the group's backdrop, so what is under the paint shows.
        self.covers.push(self.plain_path && !self.knockout_path && paint.as_ref().is_some_and(|p| p.named.is_none()));
        self.paints.push(paint);
        self.leaves.push(holds);
        self.owners.push(self.top);
        self.tags.push(self.tag);
        Some(Node::Leaf(self.shapes.len() - 1))
    }

    fn painted(&mut self, path: &BezPath, rule: FillRule, paint: &Paint, overprint: Overprint, around: Around) -> Result<Option<Node>, FlattenError> {
        let source = match paint {
            Paint::Solid(color) => match Source::new(color, overprint, self.inks)? {
                Some(s) => (!around.mask).then_some(s),
                None => return Ok(None),
            },
            Paint::Gradient { .. } => None,
        };
        Ok(self.leaf(path.clone(), rule, source, Leaf::paint(paint, overprint, around, self.inks)))
    }

    /// Makes `text` the current tag unless one is set; returns the tag to restore.
    fn push_tag(&mut self, text: Option<&str>) -> Option<usize> {
        let outer = self.tag;
        if let (None, Some(text)) = (outer, text) {
            self.texts.push(text.to_string());
            self.tag = Some(self.texts.len() - 1);
        }
        outer
    }

    fn node(&mut self, item: &Item, around: Around) -> Result<Option<Node>, FlattenError> {
        match item {
            Item::Fill(f) => self.painted(&f.path, f.rule, &f.paint, f.overprint, around),
            Item::Text(t) => {
                let outer = self.push_tag(t.text.as_deref());
                let node = self.painted(&t.outlines, FillRule::NonZero, &t.paint, t.overprint, around);
                self.tag = outer;
                node
            }
            Item::Image(im) => {
                let holds = Leaf::image(im, around, self.inks, self.notes);
                Ok(self.leaf(im.transform * Rect::new(0.0, 0.0, 1.0, 1.0).to_path(0.1), FillRule::NonZero, None, holds))
            }
            Item::Group(g) => {
                let start = self.shapes.len();
                let outer = self.push_tag(g.actual_text.as_deref());
                if let Some(clip) = &g.clip {
                    self.clip_stack.push(self.clips.len());
                    self.clips.push(ClipPath { path: clip.clone(), rule: g.clip_rule });
                }
                let around = around.within(g, self.notes);
                let (plain_path, knockout_path) = (self.plain_path, self.knockout_path);
                self.plain_path &= g.opacity >= 1.0 && g.blend == BlendMode::Normal;
                self.knockout_path |= g.knockout;
                let mut children = Vec::with_capacity(g.children.len());
                for c in &g.children {
                    match self.node(c, around)? {
                        // A clip (or a plain form) is not an element of a knockout group: the
                        // elements inside it are, and knock each other out.
                        Some(Node::Group(inner)) if g.knockout && is_plain(c) => children.extend(inner.elements()),
                        Some(n) => children.push(n),
                        None => {}
                    }
                }
                if g.clip.is_some() {
                    self.clip_stack.pop();
                }
                (self.plain_path, self.knockout_path) = (plain_path, knockout_path);
                self.tag = outer;
                Ok((!children.is_empty()).then(|| {
                    Node::Group(GroupNode {
                        opacity: unit(g.opacity),
                        blend: g.blend,
                        isolated: g.isolated,
                        knockout: g.knockout,
                        masked: g.mask.is_some(),
                        plain: is_plain(item),
                        shapes: start..self.shapes.len(),
                        children,
                    })
                }))
            }
        }
    }
}

/// A color and its alpha at one point: one subtractive value per ink (0 = no ink).
#[derive(Clone, Debug)]
struct Px {
    c: Vec<f32>,
    a: f32,
}

/// Composites the items over one region (ISO 32000-2 §11.3–11.4). Shapes are 0 or 1 across a
/// region, so a knockout group shows its last element that covers it.
struct Composer<'a> {
    /// The shapes covering the region, ascending.
    sources: &'a [usize],
    paints: &'a [Option<Source>],
    blending: Blending,
}

/// What makes the look of a region.
#[derive(Clone, Copy, PartialEq, Eq)]
enum MadeBy {
    /// [`Composer::draw`], for a region fill.
    Compositing,
    /// The plates of the region's art, for a picture. In them, the inks that overprinting paints of
    /// an isolated group leave out can be those under the group.
    Plates,
}

impl Composer<'_> {
    fn covers(&self, n: &Node) -> bool {
        match n {
            Node::Leaf(s) => self.sources.binary_search(s).is_ok(),
            Node::Group(g) => {
                let i = self.sources.partition_point(|&s| s < g.shapes.start);
                self.sources.get(i).is_some_and(|&s| s < g.shapes.end)
            }
        }
    }

    /// The shapes of `nodes` that show in the region, from the top down.
    fn shown(&self, nodes: &[Node], by: MadeBy, leaves: &[Leaf]) -> Vec<usize> {
        let mut out = Vec::new();
        for n in nodes.iter().rev() {
            if self.hides(n, by, leaves, &mut out) {
                break;
            }
        }
        out
    }

    /// Adds the shapes of `n` that show to `out`. Returns whether nothing under `n`
    /// shows. An opaque element hides the earlier ones of its own group whatever the group
    /// composites like and is masked by, and in a knockout group so does any element that
    /// [`Self::knocks_out`]. What is under a knockout group shows unless its last element hides
    /// it: that element composites with it, not with the earlier ones.
    ///
    /// [`Self::draw`] starts an isolated group without ink, so its overprinting paints hide
    /// what is under the group too.
    fn hides(&self, n: &Node, by: MadeBy, leaves: &[Leaf], out: &mut Vec<usize>) -> bool {
        if !self.covers(n) {
            return false;
        }
        match n {
            Node::Leaf(s) => leaves.get(*s).is_some_and(|leaf| {
                out.push(*s);
                leaf.hides
            }),
            Node::Group(g) if g.opacity <= 0.0 => false,
            Node::Group(g) => {
                let mut hides = false;
                for (i, c) in g.children.iter().rev().filter(|c| self.covers(c)).enumerate() {
                    let opaque = self.hides(c, by, leaves, out);
                    if i == 0 || !g.knockout {
                        hides = opaque;
                    }
                    if opaque || (g.knockout && self.knocks_out(c, leaves)) {
                        break;
                    }
                }
                let covered = by == MadeBy::Compositing && g.isolated && self.group_alpha(g) >= 1.0 - 1e-6;
                (hides || covered) && g.opacity >= 1.0 && g.blend == BlendMode::Normal && !g.masked
            }
        }
    }

    /// Whether `n`, which covers the region, clears all of it in a knockout group. A group without
    /// a soft mask does where one of its elements does ([`Leaf::knocks_out`]).
    fn knocks_out(&self, n: &Node, leaves: &[Leaf]) -> bool {
        match n {
            Node::Leaf(s) => leaves.get(*s).is_some_and(|leaf| leaf.knocks_out),
            Node::Group(g) => !g.masked && g.children.iter().any(|c| self.covers(c) && self.knocks_out(c, leaves)),
        }
    }

    /// `n`'s alpha as an element of its parent group.
    fn alpha(&self, n: &Node) -> f32 {
        match n {
            _ if !self.covers(n) => 0.0,
            Node::Leaf(_) => 1.0,
            Node::Group(g) => g.opacity * self.group_alpha(g),
        }
    }

    /// The group's own alpha, without its backdrop (§11.4.8, α_gn).
    fn group_alpha(&self, g: &GroupNode) -> f32 {
        if g.knockout {
            g.children.iter().rev().find(|c| self.covers(c)).map_or(0.0, |c| self.alpha(c))
        } else {
            g.children.iter().fold(0.0, |a, c| union(a, self.alpha(c)))
        }
    }

    /// `n` composited over `acc`.
    fn draw(&self, n: &Node, acc: Px) -> Px {
        if !self.covers(n) {
            return acc;
        }
        let g = match n {
            Node::Leaf(s) => match &self.paints[*s] {
                Some(p) => return composite(&acc, &p.value, p.named.as_deref(), 1.0, (BlendMode::Normal, self.blending)),
                None => return acc,
            },
            Node::Group(g) => g,
        };
        if g.opacity >= 1.0 && g.blend == BlendMode::Normal && !g.isolated && !g.knockout {
            return g.children.iter().fold(acc, |acc, c| self.draw(c, acc));
        }
        let init = if g.isolated { Px { c: vec![0.0; acc.c.len()], a: 0.0 } } else { acc.clone() };
        let cn = if g.knockout {
            match g.children.iter().rev().find(|c| self.covers(c)) {
                Some(c) => self.draw(c, init.clone()),
                None => init.clone(),
            }
        } else {
            g.children.iter().fold(init.clone(), |acc, c| self.draw(c, acc))
        };
        let ag = self.group_alpha(g);
        if ag <= 0.0 {
            return acc;
        }
        let c = if g.isolated {
            cn.c
        } else {
            // Take the backdrop's share out of a non-isolated group's result (§11.4.8).
            let k = init.a / ag - init.a;
            cn.c.iter().zip(&init.c).map(|(n, b)| unit(n + (n - b) * k)).collect()
        };
        composite(&acc, &c, None, ag * g.opacity, (g.blend, self.blending))
    }
}

/// `s` with alpha `a_s` composited over `b` with blend mode `mode` (§11.3.3). Inks that `named`
/// leaves out keep the backdrop's value (`CompatibleOverprint`, §11.7.4.3): as a blend function
/// that counts only as far as the backdrop covers, or with [`Blending::OnPaper`] outright.
fn composite(b: &Px, s: &[f32], named: Option<&[bool]>, a_s: f32, (mode, blending): (BlendMode, Blending)) -> Px {
    let a_r = union(b.a, a_s);
    if a_r <= 0.0 {
        return b.clone();
    }
    let mixed = blend(mode, &b.c, s, blending);
    let t = a_s / a_r;
    let c = (0..b.c.len())
        .map(|i| {
            let (cb, cs) = (b.c[i], s[i]);
            let kept = named.is_some_and(|n| !n[i]);
            if kept && blending == Blending::OnPaper {
                return cb;
            }
            unit((1.0 - t) * cb + t * ((1.0 - b.a) * cs + b.a * if kept { cb } else { mixed[i] }))
        })
        .collect();
    Px { c, a: a_r }
}

/// B(c_b, c_s) per ink, on subtractive values: the additive formulas on complemented values
/// (§11.3.5). Non-separable modes blend C, M and Y as RGB, keep the backdrop's K (the source's
/// for Luminosity), and act as Normal on spot inks (§11.3.5.3), as Difference and Exclusion do
/// with [`Blending::PageGroup`] (§11.7.4.2).
fn blend(mode: BlendMode, b: &[f32], s: &[f32], blending: Blending) -> Vec<f32> {
    if mode == BlendMode::Normal {
        return s.to_vec();
    }
    if mode.is_non_separable() {
        let mut out = s.to_vec();
        if let ([b0, b1, b2, bk, ..], [s0, s1, s2, sk, ..]) = (b, s) {
            let m = non_separable(mode, [1.0 - b0, 1.0 - b1, 1.0 - b2], [1.0 - s0, 1.0 - s1, 1.0 - s2]);
            for (o, v) in out.iter_mut().zip(m) {
                *o = 1.0 - v;
            }
            out[3] = if mode == BlendMode::Luminosity { *sk } else { *bk };
        }
        return out;
    }
    let f = separable(mode);
    let mut out: Vec<f32> = b.iter().zip(s).map(|(b, s)| 1.0 - f(1.0 - unit(*b), 1.0 - unit(*s))).collect();
    if blending == Blending::PageGroup && matches!(mode, BlendMode::Difference | BlendMode::Exclusion) {
        out.iter_mut().zip(s).skip(Process::ALL.len()).for_each(|(o, s)| *o = *s);
    }
    out
}

fn separable(mode: BlendMode) -> fn(f32, f32) -> f32 {
    use BlendMode as B;
    match mode {
        B::Multiply => |b, s| b * s,
        B::Screen => screen,
        B::Overlay => |b, s| hard_light(s, b),
        B::Darken => f32::min,
        B::Lighten => f32::max,
        B::ColorDodge => |b, s| {
            if b <= 0.0 {
                0.0
            } else if s >= 1.0 {
                1.0
            } else {
                (b / (1.0 - s)).min(1.0)
            }
        },
        B::ColorBurn => |b, s| {
            if b >= 1.0 {
                1.0
            } else if s <= 0.0 {
                0.0
            } else {
                1.0 - ((1.0 - b) / s).min(1.0)
            }
        },
        B::HardLight => hard_light,
        B::SoftLight => |b, s| {
            if s <= 0.5 {
                b - (1.0 - 2.0 * s) * b * (1.0 - b)
            } else {
                let d = if b <= 0.25 { ((16.0 * b - 12.0) * b + 4.0) * b } else { b.sqrt() };
                b + (2.0 * s - 1.0) * (d - b)
            }
        },
        B::Difference => |b, s| (b - s).abs(),
        B::Exclusion => |b, s| b + s - 2.0 * b * s,
        B::Normal | B::Hue | B::Saturation | B::Color | B::Luminosity => |_, s| s,
    }
}

fn non_separable(mode: BlendMode, b: [f32; 3], s: [f32; 3]) -> [f32; 3] {
    match mode {
        BlendMode::Hue => set_lum(set_sat(s, sat(b)), lum(b)),
        BlendMode::Saturation => set_lum(set_sat(b, sat(s)), lum(b)),
        BlendMode::Color => set_lum(s, lum(b)),
        BlendMode::Luminosity => set_lum(b, lum(s)),
        _ => s,
    }
}

fn screen(b: f32, s: f32) -> f32 {
    b + s - b * s
}

fn hard_light(b: f32, s: f32) -> f32 {
    if s <= 0.5 { b * 2.0 * s } else { screen(b, 2.0 * s - 1.0) }
}

fn lum(c: [f32; 3]) -> f32 {
    0.3 * c[0] + 0.59 * c[1] + 0.11 * c[2]
}

fn sat(c: [f32; 3]) -> f32 {
    c[0].max(c[1]).max(c[2]) - c[0].min(c[1]).min(c[2])
}

/// `c` moved back into gamut keeping its luminance. A gray is clamped instead of scaled by 0/0.
fn clip_color(c: [f32; 3]) -> [f32; 3] {
    let l = lum(c);
    let (n, x) = (c[0].min(c[1]).min(c[2]), c[0].max(c[1]).max(c[2]));
    let mut c = c;
    if n < 0.0 {
        c = if l - n > f32::EPSILON { c.map(|v| l + (v - l) * l / (l - n)) } else { c.map(|v| v.max(0.0)) };
    }
    if x > 1.0 {
        c = if x - l > f32::EPSILON { c.map(|v| l + (v - l) * (1.0 - l) / (x - l)) } else { c.map(|v| v.min(1.0)) };
    }
    c
}

fn set_lum(c: [f32; 3], l: f32) -> [f32; 3] {
    let d = l - lum(c);
    clip_color(c.map(|v| v + d))
}

fn set_sat(c: [f32; 3], s: f32) -> [f32; 3] {
    let (n, x) = (c[0].min(c[1]).min(c[2]), c[0].max(c[1]).max(c[2]));
    if x <= n {
        return [0.0; 3];
    }
    c.map(|v| (v - n) * s / (x - n))
}

fn union(a: f32, b: f32) -> f32 {
    a + b - a * b
}

fn unit(v: f32) -> f32 {
    if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 }
}

#[cfg(test)]
mod tests {
    use kurbo::Point;

    use super::*;
    use crate::flatten::GroupItem;

    const C: InkId = InkId::process(Process::Cyan);
    const M: InkId = InkId::process(Process::Magenta);
    const Y: InkId = InkId::process(Process::Yellow);
    const K: InkId = InkId::process(Process::Black);

    fn fill(r: Rect, tints: &[(InkId, f32)], overprint: Overprint) -> Item {
        Item::Fill(FillItem { path: r.to_path(0.1), rule: FillRule::NonZero, paint: Paint::Solid(InkColor::Tints(tints.to_vec())), overprint })
    }

    fn solid(r: Rect, tints: &[(InkId, f32)]) -> Item {
        fill(r, tints, Overprint::default())
    }

    fn group(opacity: f32, blend: BlendMode, children: Vec<Item>) -> GroupItem {
        GroupItem {
            opacity,
            blend,
            isolated: false,
            knockout: false,
            clip: None,
            clip_rule: FillRule::NonZero,
            mask: None,
            actual_text: None,
            children,
        }
    }

    fn list(inks: InkSet, items: Vec<Item>) -> DisplayList {
        DisplayList { page: Rect::new(0.0, 0.0, 600.0, 800.0), inks, items }
    }

    fn flat(list: &DisplayList) -> Flattened {
        flatten(list, &FlattenOptions::default()).unwrap()
    }

    /// The fill painting `(x, y)` and its tint of each of `inks`.
    fn at<'a>(f: &'a Flattened, x: f64, y: f64, inks: &[InkId]) -> (&'a FillItem, Vec<f32>) {
        let p = Point::new(x, y);
        let hit = f.items.iter().rev().find_map(|i| match i {
            Item::Fill(fi) if fi.path.winding(p) != 0 => Some(fi),
            _ => None,
        });
        let fi = hit.unwrap_or_else(|| panic!("nothing paints {p:?}"));
        let Paint::Solid(InkColor::Tints(t)) = &fi.paint else { panic!("{:?}", fi.paint) };
        let tint = |id: InkId| t.iter().find(|(i, _)| *i == id).map_or(0.0, |(_, v)| (v * 1000.0).round() / 1000.0);
        (fi, inks.iter().map(|&id| tint(id)).collect())
    }

    #[test]
    fn overprint_keeps_the_inks_a_paint_leaves_out() {
        let op = Overprint { fill: true, ..Overprint::default() };
        let opm = Overprint { nonzero: true, ..op };
        let cyan = || solid(Rect::new(0.0, 0.0, 100.0, 100.0), &[(C, 1.0)]);
        // A 50% yellow strip over both, so that neither is kept as it is.
        let veil = || Item::Group(group(0.5, BlendMode::Normal, vec![solid(Rect::new(0.0, 90.0, 150.0, 100.0), &[(Y, 1.0)])]));
        let top = |tints: &[(InkId, f32)], o| list(InkSet::new(), vec![cyan(), fill(Rect::new(50.0, 0.0, 150.0, 100.0), tints, o), veil()]);

        let f = flat(&top(&[(K, 1.0)], op));
        let (fi, v) = at(&f, 75.0, 50.0, &[C, M, Y, K]);
        assert_eq!(v, [1.0, 0.0, 0.0, 1.0], "K100 overprints cyan");
        assert_eq!(fi.overprint, Overprint::default(), "the composite needs no overprint");
        let (fi, _) = at(&f, 125.0, 50.0, &[K]);
        assert_eq!((fi.paint.clone(), fi.overprint), (Paint::Solid(InkColor::Tints(vec![(K, 1.0)])), op), "a paint shown as it is stays");
        assert_eq!(at(&flat(&top(&[(K, 1.0)], Overprint::default())), 75.0, 50.0, &[C, K]).1, [0.0, 1.0], "knocks out");

        let magenta = [(C, 0.0), (M, 1.0), (Y, 0.0), (K, 0.0)];
        assert_eq!(at(&flat(&top(&magenta, opm)), 75.0, 50.0, &[C, M]).1, [1.0, 1.0], "OPM 1: a zero component keeps the backdrop");
        assert_eq!(at(&flat(&top(&magenta, op)), 75.0, 50.0, &[C, M]).1, [0.0, 1.0], "OPM 0: zero is a value");
    }

    #[test]
    fn knockout_group_shows_its_backdrop_under_a_later_element() {
        let half_yellow = Item::Group(group(0.5, BlendMode::Normal, vec![solid(Rect::new(0.0, 0.0, 100.0, 100.0), &[(Y, 1.0)])]));
        let g =
            GroupItem { knockout: true, ..group(1.0, BlendMode::Normal, vec![solid(Rect::new(0.0, 0.0, 100.0, 100.0), &[(M, 1.0)]), half_yellow]) };
        let l = list(InkSet::new(), vec![solid(Rect::new(0.0, 0.0, 100.0, 100.0), &[(C, 1.0)]), Item::Group(g)]);
        assert_eq!(at(&flat(&l), 50.0, 50.0, &[C, M, Y]).1, [0.5, 0.0, 0.5]);
    }

    #[test]
    fn even_odd_clip_leaves_its_hole_unpainted() {
        // Two nested squares drawn in the same direction: filled even-odd, the inner one is a hole.
        let mut ring = Rect::new(0.0, 0.0, 100.0, 100.0).to_path(0.1);
        ring.extend(Rect::new(25.0, 25.0, 75.0, 75.0).to_path(0.1));
        let half_black = Item::Group(group(0.5, BlendMode::Normal, vec![solid(Rect::new(0.0, 0.0, 100.0, 100.0), &[(K, 1.0)])]));
        let clip = GroupItem { clip: Some(ring), clip_rule: FillRule::EvenOdd, ..group(1.0, BlendMode::Normal, vec![half_black]) };
        let f = flat(&list(InkSet::new(), vec![solid(Rect::new(0.0, 0.0, 100.0, 100.0), &[(C, 1.0)]), Item::Group(clip)]));
        assert_eq!(at(&f, 10.0, 50.0, &[C, K]).1, [0.5, 0.5]);
        assert_eq!(at(&f, 50.0, 50.0, &[C, K]).1, [1.0, 0.0], "the hole shows the cyan under it");
    }

    #[test]
    fn opaque_members_with_no_transparency_above_them_stay_as_they_are() {
        // A background frame, body text on it, and a transparent object over the frame only: the
        // boxes put all three in one group, but only the frame is under transparency.
        let text = solid(Rect::new(10.0, 10.0, 50.0, 20.0), &[(K, 1.0)]);
        let veiled = |items: Vec<Item>| {
            let mut items = items;
            items.push(Item::Group(group(0.5, BlendMode::Normal, vec![solid(Rect::new(100.0, 100.0, 150.0, 150.0), &[(M, 1.0)])])));
            list(InkSet::new(), items)
        };
        let f = flat(&veiled(vec![solid(Rect::new(0.0, 0.0, 200.0, 200.0), &[(C, 0.2)]), text.clone()]));
        assert_eq!((f.report.kept, f.report.flattened), (1, 2));
        assert_eq!(f.items.last(), Some(&text), "the text is drawn as it is, over the fills");
        assert_eq!(at(&f, 125.0, 125.0, &[C, M]).1, [0.1, 0.5]);
        assert_eq!(at(&f, 5.0, 5.0, &[C, K]).1, [0.2, 0.0]);
        // Under the text, the frame's fill goes on.
        let fills = Flattened { items: f.items[..f.items.len() - 1].to_vec(), ..f.clone() };
        assert_eq!(at(&fills, 30.0, 15.0, &[C, K]).1, [0.2, 0.0]);

        // Under an opaque rectangle that is itself under the transparency, the text is flattened.
        let over = solid(Rect::new(40.0, 0.0, 120.0, 120.0), &[(Y, 1.0)]);
        let f = flat(&veiled(vec![text.clone(), over]));
        assert_eq!((f.report.kept, f.report.flattened), (0, 3));
        assert_eq!(at(&f, 20.0, 15.0, &[Y, K]).1, [0.0, 1.0]);
        assert_eq!(at(&f, 45.0, 15.0, &[Y, K]).1, [1.0, 0.0]);
    }

    #[test]
    fn hidden_art_of_a_whole_group_counts_only_past_the_work_limit() {
        let (inks, notes) = (InkSet::new(), PageNotes::default());
        let mut b = Builder::new(&inks, &notes);
        let area = Rect::new(0.0, 0.0, 100.0, 100.0);
        let nodes: Vec<Node> = [C, K].iter().map(|id| b.node(&solid(area, &[(*id, 1.0)]), Around::default()).unwrap().unwrap()).collect();
        let limits = FlattenSweepLimits::default();
        let regions = geom::regions_with_limits(&b.shapes, &b.clips, geom::DEFAULT_SLIVER, limits.max_sweep_work, limits.max_sweep_units).unwrap();
        let inks_within = |work| shown_somewhere(&nodes, &b, &regions, work).leaf.inks.into_iter().collect::<Vec<_>>();
        assert_eq!(inks_within(MAX_SHOWN_WORK), [K]);
        assert_eq!(inks_within(0), [C, K]);
    }

    #[test]
    fn a_group_with_too_many_segments_goes_to_complex_unbuilt() {
        let mut path = BezPath::new();
        path.move_to(Point::new(0.0, 0.0));
        for i in 0..=MAX_GROUP_SEGMENTS {
            path.line_to(Point::new((i % 100) as f64, (i / 100) as f64));
        }
        path.close_path();
        let crowded = Item::Fill(FillItem {
            path,
            rule: FillRule::NonZero,
            paint: Paint::Solid(InkColor::Tints(vec![(C, 1.0)])),
            overprint: Overprint::default(),
        });
        let f = flat(&list(InkSet::new(), vec![Item::Group(group(0.5, BlendMode::Normal, vec![crowded]))]));
        assert_eq!(f.report.complex_groups.len(), 1);
        assert!(matches!(f.report.complex_groups[0].reason, ComplexReason::TooManySegments(n) if n > MAX_GROUP_SEGMENTS), "{:?}", f.report);
        assert_eq!(f.report.regions, 0, "the arrangement was not built");
    }

    #[test]
    fn a_group_with_too_many_segments_still_rejects_non_finite_points() {
        let mut path = BezPath::new();
        path.move_to(Point::new(0.0, 0.0));
        for i in 0..=MAX_GROUP_SEGMENTS {
            path.line_to(Point::new((i % 100) as f64, (i / 100) as f64));
        }
        path.line_to(Point::new(f64::NAN, 0.0));
        path.close_path();
        let crowded = Item::Fill(FillItem {
            path,
            rule: FillRule::NonZero,
            paint: Paint::Solid(InkColor::Tints(vec![(C, 1.0)])),
            overprint: Overprint::default(),
        });
        let l = list(InkSet::new(), vec![Item::Group(group(0.5, BlendMode::Normal, vec![crowded]))]);
        assert!(flatten(&l, &FlattenOptions::default()).is_err());
    }

    #[test]
    fn sweep_limits_send_the_group_to_complex() {
        let l = list(
            InkSet::new(),
            vec![
                solid(Rect::new(0.0, 0.0, 100.0, 100.0), &[(M, 1.0)]),
                Item::Group(group(0.5, BlendMode::Normal, vec![solid(Rect::new(50.0, 0.0, 150.0, 100.0), &[(C, 1.0)])])),
            ],
        );
        assert!(flat(&l).report.complex_groups.is_empty());

        for limits in [
            FlattenSweepLimits { max_sweep_work: 1, ..FlattenSweepLimits::default() },
            FlattenSweepLimits { max_sweep_units: 1, ..FlattenSweepLimits::default() },
        ] {
            let f = flatten_with_limits(&l, &FlattenOptions::default(), &limits).unwrap();
            assert_eq!(f.report.complex_groups, [ComplexGroup { items: vec![0, 1], reason: ComplexReason::Degenerate }], "{limits:?}");
        }
    }
}
