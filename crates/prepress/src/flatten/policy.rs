//! How a page is flattened beyond [`FlattenOptions`](super::FlattenOptions), applied around
//! [`flatten`](super::flatten): the settings, what the cutting records for them ([`Cut`]), and
//! [`prepare`], which turns a page's display list into what is written and the region list of the
//! report. With the default settings the page is what [`flatten`](super::flatten) makes of it.

use std::collections::{BTreeMap, BTreeSet};

use craft_pdf::interpret::color::CmykConversion;
use craft_pdf::write::backend::configure::PdfVersion;
use kurbo::{BezPath, Rect, Shape as _};

use super::compose::{self, flatten_cut};
use super::notes::PageNotes;
use super::process::{self, Spots};
use super::raster::picture_ppi;
use super::write::max_colorants;
use super::{
    ComplexReason, ComplexRegion, DisplayList, FlattenError, FlattenOptions, FlattenSweepLimits, Flattened, GroupItem, ImageItem, ImageSpace, Item,
    Mask, MaskKind, Paint,
};
use crate::ink::{InkColor, InkId, InkSet, Overprint, Process};
use crate::plates::Blending;

/// How [`flatten_pages`](super::flatten_pages) flattens a page. The default flattens as
/// [`flatten_document`](super::flatten_document) does.
///
/// ```
/// use craft_prepress::flatten::{FlattenOptions, FlattenSettings};
/// let settings = FlattenSettings {
///     cut: FlattenOptions { raster_dpi: 1200.0, ..FlattenOptions::default() },
///     gradient_dpi: Some(300.0),
///     keep_strokes: true,
///     ..FlattenSettings::default()
/// };
/// ```
///
/// Fill in the settings you don't name from the default, as here: later versions add some.
#[derive(Clone, Debug, PartialEq)]
pub struct FlattenSettings {
    /// How transparent art is cut, and the resolution of pictures [`Self::gradient_dpi`] isn't for.
    pub cut: FlattenOptions,
    /// The resolution of pictures that show a gradient, a mesh or function-based shading, or art
    /// a soft mask fades, such as a shadow, a glow or a feathered edge; and the one the page's
    /// function-based and mesh shadings are sampled at. A soft mask with one value everywhere is
    /// an opacity, and one that only cuts out a shape is a clip: neither counts. An image whose
    /// own soft mask has values between on and off does, and so does any image in a luminosity
    /// mask.
    ///
    /// `None`, or a value that isn't a positive number, uses [`FlattenOptions::raster_dpi`] and,
    /// for the page's shadings,
    /// [`ReadOptions::raster_dpi`](super::pdf::ReadOptions::raster_dpi). When it differs from
    /// [`FlattenOptions::raster_dpi`], touching regions of the two resolutions become separate
    /// pictures instead of one.
    pub gradient_dpi: Option<f32>,
    /// A stroke no region cuts is written as a stroke with its path, width, caps, joins, miter
    /// limit and dashes, instead of as its outline. A stroke of width 0 is written 0.1 points
    /// wide, as it is outlined. Strokes in the cells of a tiling pattern may stay outlines.
    pub keep_strokes: bool,
    /// Pictures are clipped to their region. When `false`, a picture fills its region's bounding
    /// rectangle and shows everything painted there up to its place in the painting order; pieces
    /// under it that lie wholly inside the rectangle are left out. Art painted later, such as text
    /// above the transparency, stays as it is over the picture.
    pub clip_regions: bool,
    /// Text is written as its outlines, keeping its Unicode text as replacement text, on a page
    /// where something was flattened.
    pub outline_text: bool,
    /// What happens to spot inks where paints overlap in flattened art.
    pub spot_overlaps: SpotOverlaps,
    /// What happens to a color or picture with more inks than the output's PDF version takes
    /// ([`max_colorants`]).
    pub over_limit: OverLimit,
    /// What transparent art blends with, in regions and pictures alike. Separate the flattened
    /// page and the live one with the same value ([`plates_with`](crate::plates_with)).
    pub blending: Blending,
}

impl Default for FlattenSettings {
    fn default() -> Self {
        Self {
            cut: FlattenOptions::default(),
            gradient_dpi: None,
            keep_strokes: false,
            clip_regions: true,
            outline_text: false,
            spot_overlaps: SpotOverlaps::Keep,
            over_limit: OverLimit::Fail,
            blending: Blending::OnPaper,
        }
    }
}

impl FlattenSettings {
    /// [`Self::gradient_dpi`], when it is a resolution.
    pub(super) fn gradient(&self) -> Option<f32> {
        self.gradient_dpi.filter(|d| d.is_finite() && *d > 0.0)
    }
}

/// What [`FlattenSettings::spot_overlaps`] does with the spot inks of an overlap: a region of
/// flattened art that shows two or more paints with ink on them. A spot ink that shows alone
/// stays a spot ink, also at an opacity below 1 over paper. A group of items that becomes a
/// picture whole ([`RasterRegion::whole`]) counts as one region.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum SpotOverlaps {
    /// They stay spot inks.
    #[default]
    Keep,
    /// The composited color moves into the process inks through each spot's alternate color. An
    /// opaque item above the overlap that overprints one of its spots, or a tint of a process
    /// ink, is part of the flattened art then.
    ToProcess,
}

/// What [`FlattenSettings::over_limit`] does with more inks than the output's PDF version takes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum OverLimit {
    /// Writing the page fails ([`WriteError::Colorants`](super::write::WriteError::Colorants),
    /// [`WriteError::SpotInks`](super::write::WriteError::SpotInks)).
    #[default]
    Fail,
    /// The spot inks of that color or picture become process color, in kept items too.
    ///
    /// A kept gradient or image that overprints then replaces every process ink under it, also
    /// those it has none of: a PDF has no nonzero overprint for them (ISO 32000-1, 8.6.7).
    ToProcess,
}

/// The regions of a flattened page and its spot inks that became process color.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct PageRegions {
    /// The regions on the page, in painting order; none for a page without transparency.
    pub regions: Vec<FlatRegion>,
    /// Spot inks converted by [`FlattenSettings::spot_overlaps`] and
    /// [`FlattenSettings::over_limit`].
    pub spots: SpotConversion,
}

/// A region of flattened art.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct FlatRegion {
    /// Its bounding rectangle on the page, in page space.
    pub rect: Rect,
    /// How it is written.
    pub kind: RegionKind,
    /// Its spot inks became process color.
    pub to_process: bool,
}

/// How a [`FlatRegion`] is written.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum RegionKind {
    /// As a filled path.
    Vector,
    /// As a picture, unless it has no ink.
    Raster(RasterRegion),
}

/// Why a region is a picture, and its resolution.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct RasterRegion {
    /// The kinds of art in the region that have no single color.
    pub reach: Reach,
    /// Set when the picture is a whole group of overlapping items.
    pub whole: Option<ComplexReason>,
    /// The picture is clipped to the region ([`FlattenSettings::clip_regions`]).
    pub clipped: bool,
    /// The resolution the settings ask for.
    pub asked_ppi: f32,
    /// The resolution used: lower than asked for a region past
    /// [`MAX_RASTER_PIXELS`](super::raster::MAX_RASTER_PIXELS), and 0 when no picture can be made
    /// at the one asked for (it isn't a positive number).
    pub ppi: f32,
}

impl RasterRegion {
    /// Whether the picture has a lower resolution than the settings ask for.
    pub fn lowered(&self) -> bool {
        self.ppi < self.asked_ppi
    }
}

/// Art without a single color.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Reach {
    /// A gradient, or a mesh or function-based shading.
    pub gradient: bool,
    /// A raster image, or a tiling pattern read as one.
    pub image: bool,
    /// A soft mask, or an image with one. Also a mask that is an opacity or a clip, which doesn't
    /// count for [`FlattenSettings::gradient_dpi`].
    pub soft_mask: bool,
}

/// Spot inks that became process color.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct SpotConversion {
    /// Regions converted ([`FlatRegion::to_process`]).
    pub regions: usize,
    /// Items outside the flattened art converted because of [`OverLimit::ToProcess`].
    pub items: usize,
    /// The names of the spot inks converted, sorted.
    pub names: Vec<String>,
}

/// What a painted shape holds.
#[derive(Clone, Debug, Default)]
pub(super) struct Leaf {
    pub reach: Reach,
    /// A soft mask fades it ([`Masked::fades`], [`PageNotes::is_fading`]).
    pub fades: bool,
    /// The inks it puts on the page somewhere.
    pub inks: BTreeSet<InkId>,
    /// Nothing under it shows.
    pub hides: bool,
}

/// The soft masks around an item.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Masked {
    /// There is one.
    pub any: bool,
    /// One of them changes gradually ([`mask_fades`]).
    pub fades: bool,
}

impl Masked {
    /// For the children of `group`, itself inside `self`.
    pub fn within(self, group: &GroupItem, notes: &PageNotes) -> Self {
        let mask = group.mask.as_deref();
        Self { any: self.any || mask.is_some(), fades: self.fades || mask.is_some_and(|m| mask_fades(m, notes)) }
    }
}

/// Whether the values of `mask` change gradually somewhere: not for one value everywhere, which
/// is an opacity, nor for steps between flat values, which are a clip.
fn mask_fades(mask: &Mask, notes: &PageNotes) -> bool {
    // An image's colors count as a gradual change without looking at them.
    fn changes(item: &Item, luminosity: bool, notes: &PageNotes) -> bool {
        match item {
            Item::Fill(f) => luminosity && matches!(f.paint, Paint::Gradient { .. }),
            Item::Text(t) => luminosity && matches!(t.paint, Paint::Gradient { .. }),
            Item::Image(im) => luminosity || im.smask.as_ref().is_some_and(|a| notes.is_fading(a)),
            Item::Group(g) => g.mask.as_deref().is_some_and(|m| mask_fades(m, notes)) || g.children.iter().any(|c| changes(c, luminosity, notes)),
        }
    }
    let flat = mask.transfer.as_ref().is_some_and(|t| t.iter().all(|v| Some(v) == t.first()));
    !flat && mask.group.children.iter().any(|c| changes(c, mask.kind == MaskKind::Luminosity, notes))
}

impl Leaf {
    /// Of `paint`, inside the soft masks `masked`.
    pub fn paint(paint: &Paint, overprint: Overprint, masked: Masked, set: &InkSet) -> Self {
        let mut inks = BTreeSet::new();
        let mut gradient = false;
        match paint {
            Paint::Solid(color) => color_inks(color, set, &mut inks),
            Paint::Gradient { stops, .. } => {
                gradient = true;
                stops.iter().for_each(|(_, color)| color_inks(color, set, &mut inks));
            }
        }
        Self { reach: Reach { gradient, image: false, soft_mask: masked.any }, fades: masked.fades, inks, hides: !masked.any && !overprint.fill }
    }

    pub fn image(im: &ImageItem, masked: Masked, set: &InkSet, notes: &PageNotes) -> Self {
        let shading = notes.is_shading(&im.samples);
        let inks = match &im.space {
            ImageSpace::Gray => BTreeSet::from([InkId::process(Process::Black)]),
            ImageSpace::Rgb | ImageSpace::Cmyk => Process::ALL.map(InkId::process).into(),
            ImageSpace::Inks(ids) => ids.iter().copied().filter(|id| set.get(*id).is_some()).collect(),
        };
        // A shading's alpha is the shape it paints; a placed image's is a soft mask.
        let reach = Reach { gradient: shading, image: !shading, soft_mask: masked.any || (im.smask.is_some() && !shading) };
        let fades = masked.fades || im.smask.as_ref().is_some_and(|a| notes.is_fading(a));
        Self { reach, fades, inks, hides: !masked.any && im.smask.is_none() && !im.overprint.fill }
    }

    pub fn join(&mut self, other: &Self) {
        self.reach.gradient |= other.reach.gradient;
        self.reach.image |= other.reach.image;
        self.reach.soft_mask |= other.reach.soft_mask;
        self.fades |= other.fades;
        self.inks.extend(&other.inks);
    }

    /// Whether [`FlattenSettings::gradient_dpi`] is for it.
    fn is_smooth(&self) -> bool {
        self.reach.gradient || self.fades
    }

    fn has_spot(&self) -> bool {
        self.inks.iter().any(|id| process::is_spot(*id))
    }
}

fn color_inks(color: &InkColor, set: &InkSet, out: &mut BTreeSet<InkId>) {
    match color {
        InkColor::Tints(tints) => out.extend(tints.iter().filter(|(_, t)| *t > 0.0).map(|(id, _)| *id)),
        InkColor::All(t) if *t > 0.0 => out.extend(set.iter().map(|(id, _)| id)),
        InkColor::All(_) | InkColor::None => {}
    }
}

/// What shows in a part of the flattened art, of one look or several.
#[derive(Clone, Debug, Default)]
pub(super) struct Piece {
    pub leaf: Leaf,
    /// Somewhere in it two or more paints with ink show, one of them with a spot ink
    /// ([`SpotOverlaps`]).
    pub overlap: bool,
}

impl Piece {
    /// Of one place where `shown` show.
    pub fn of<'l>(shown: impl IntoIterator<Item = &'l Leaf>) -> Self {
        let (mut leaf, mut inked) = (Leaf::default(), 0);
        for l in shown {
            leaf.join(l);
            inked += usize::from(!l.inks.is_empty());
        }
        let overlap = inked > 1 && leaf.has_spot();
        Self { leaf, overlap }
    }

    pub fn join(&mut self, other: &Self) {
        self.leaf.join(&other.leaf);
        self.overlap |= other.overlap;
    }
}

/// What [`flatten_cut`] needs beyond [`FlattenOptions`], and what it records.
pub(super) struct Cut<'a> {
    pub limits: FlattenSweepLimits,
    pub notes: &'a PageNotes,
    pub blending: Blending,
    /// Regions with a resolution of their own ([`FlattenSettings::gradient_dpi`]) and others
    /// don't merge.
    pub smooth_apart: bool,
    /// Overlaps with a spot ink and other regions don't merge.
    pub spots_apart: bool,
    /// The fewest inks in a group of overlapping items with which its regions may convert.
    pub converts_from: Option<usize>,
    pub trace: Trace,
}

impl<'a> Cut<'a> {
    pub fn new(limits: FlattenSweepLimits, notes: &'a PageNotes) -> Self {
        Self { limits, notes, blending: Blending::default(), smooth_apart: false, spots_apart: false, converts_from: None, trace: Trace::default() }
    }

    /// Regions of one class merge where they touch. Classes are painted in ascending order.
    pub fn class(&self, region: &RegionTrace) -> (bool, bool) {
        (self.smooth_apart && !region.piece.leaf.is_smooth(), self.spots_apart && region.piece.overlap)
    }

    /// The items of `group` that are cut with its transparent art although they are opaque. An
    /// item that overprints replaces the inks it names. Painted as it is over a region that
    /// converted, it would leave the ink that came from its spot, and replace what came from
    /// others along with a process ink it names; ink at 100% replaces either way.
    pub fn replacing_converted(&self, list: &DisplayList, group: &[usize]) -> Vec<usize> {
        let Some(from) = self.converts_from else { return Vec::new() };
        let mut under = BTreeSet::new();
        let mut found = Vec::new();
        for &i in group {
            let Some(item) = list.items.get(i) else { continue };
            let wrong = |id: &InkId, tint: f32| if process::is_spot(*id) { under.contains(id) } else { tint < 1.0 };
            if under.iter().any(|id| process::is_spot(*id)) && process::replaced(item).iter().any(|(id, tint)| wrong(id, *tint)) {
                found.push(i);
            }
            leaves_of(item, list.page, &list.inks, self.notes, &mut |_, leaf| under.extend(leaf.inks));
        }
        if under.len() >= from { found } else { Vec::new() }
    }
}

/// Where the parts of a [`Flattened`] page come from.
#[derive(Debug, Default)]
pub(super) struct Trace {
    /// Per item of the display list.
    pub list: Vec<ListTrace>,
    /// Per item of [`Flattened::items`].
    pub items: Vec<ItemTrace>,
    /// Per region of [`Flattened::complex`].
    pub complex: Vec<RegionTrace>,
}

/// When an item of the display list is painted.
#[derive(Clone, Copy, Debug)]
pub(super) struct ListTrace {
    /// The index of the item in whose place it is painted: its own, or that of its group's last
    /// transparent item.
    pub step: usize,
    /// It is part of the group's regions, which come before the group's other items.
    pub cut: bool,
}

#[derive(Clone, Debug)]
pub(super) enum ItemTrace {
    Kept,
    /// A region fill, or a group of them, and what shows in each.
    Fills(Vec<Piece>),
}

#[derive(Clone, Debug)]
pub(super) struct RegionTrace {
    /// See [`ListTrace::step`].
    pub step: usize,
    pub piece: Piece,
}

/// A page ready to be written or reported.
pub(super) struct Prepared {
    pub flat: Flattened,
    /// Per region of [`Flattened::complex`], which are in painting order.
    pub pictures: Vec<Picture>,
    pub regions: PageRegions,
}

/// How a complex region's picture is made.
#[derive(Clone, Debug)]
pub(super) struct Picture {
    pub dpi: f32,
    /// The spot inks of the finished picture become process color.
    pub to_process: bool,
    /// The picture fills its region's rectangle, over other art: paper when nothing has ink.
    pub fills_rect: bool,
    /// The only inks that show in the region, when the number of inks is limited: a picture also
    /// has the art around its region.
    pub only: Option<BTreeSet<InkId>>,
}

/// Flattens `list` by `settings` for an output of PDF `version`.
pub(super) fn prepare(
    list: &DisplayList,
    notes: &PageNotes,
    settings: &FlattenSettings,
    version: PdfVersion,
    cms: &dyn CmykConversion,
    limits: &FlattenSweepLimits,
) -> Result<Prepared, FlattenError> {
    let line_dpi = settings.cut.raster_dpi;
    let gradient_dpi = settings.gradient().unwrap_or(line_dpi);
    let spots_apart = settings.spot_overlaps == SpotOverlaps::ToProcess;
    let past_limit = (settings.over_limit == OverLimit::ToProcess).then(|| max_colorants(version) + 1);
    let converts_from = if spots_apart { Some(0) } else { past_limit };
    let mut cut = Cut { blending: settings.blending, smooth_apart: gradient_dpi != line_dpi, spots_apart, converts_from, ..Cut::new(*limits, notes) };
    let mut flat = flatten_cut(list, &settings.cut, &mut cut)?;
    let mut trace = cut.trace;
    let asked = |t: &RegionTrace| if t.piece.leaf.is_smooth() { gradient_dpi } else { line_dpi };
    let filled = if settings.clip_regions { vec![false; flat.complex.len()] } else { unclip(list, notes, &mut flat, &mut trace, line_dpi) };
    if settings.outline_text && flat.report.flattened > 0 {
        flat.items.iter_mut().for_each(outline_text);
    }

    let mut spots = Spots::new(&list.inks, cms, max_colorants(version), settings);
    let mut fills = Vec::new();
    for (item, from) in flat.items.iter_mut().zip(&trace.items) {
        match from {
            ItemTrace::Kept => spots.item(item),
            ItemTrace::Fills(pieces) => fills.push(spots.fills(item, pieces)),
        }
    }

    let mut regions = Vec::new();
    let mut pictures = Vec::with_capacity(flat.complex.len());
    let mut complex = flat.complex.iter().zip(&trace.complex).zip(filled).peekable();
    let mut fills = fills.into_iter();
    for at in 0..=flat.items.len() {
        while let Some(((region, from), fills_rect)) = complex.next_if(|((r, _), _)| r.at <= at) {
            let to_process = spots.picture(&from.piece.leaf.inks, from.piece.overlap);
            let asked_ppi = asked(from);
            let bounds = region.path.bounding_box();
            if let Some(rect) = on_page(bounds, list.page) {
                let kind = RegionKind::Raster(RasterRegion {
                    reach: from.piece.leaf.reach,
                    whole: region.whole,
                    clipped: !fills_rect,
                    asked_ppi,
                    ppi: picture_ppi(bounds, list.page, asked_ppi).unwrap_or(0.0),
                });
                regions.push(FlatRegion { rect, kind, to_process });
            }
            let only = (settings.over_limit == OverLimit::ToProcess && !to_process).then(|| from.piece.leaf.inks.clone());
            pictures.push(Picture { dpi: asked_ppi, to_process, fills_rect, only });
        }
        if let (Some(item), Some(ItemTrace::Fills(_))) = (flat.items.get(at), trace.items.get(at)) {
            let converted = fills.next().unwrap_or_default();
            for (path, to_process) in fill_paths(item).into_iter().zip(converted) {
                if let Some(rect) = on_page(path.bounding_box(), list.page) {
                    regions.push(FlatRegion { rect, kind: RegionKind::Vector, to_process });
                }
            }
        }
    }
    Ok(Prepared { flat, pictures, regions: PageRegions { regions, spots: spots.report } })
}

/// The part of `rect` on the page, if it has an area.
fn on_page(rect: Rect, page: Rect) -> Option<Rect> {
    let r = rect.intersect(page);
    (r.is_finite() && r.width() > 0.0 && r.height() > 0.0).then_some(r)
}

/// The paths of a region fill, or of a group of them.
fn fill_paths(item: &Item) -> Vec<&BezPath> {
    match item {
        Item::Fill(f) => vec![&f.path],
        Item::Group(g) => g.children.iter().flat_map(fill_paths).collect(),
        Item::Text(_) | Item::Image(_) => Vec::new(),
    }
}

/// `item`'s text without its fonts, which the writer then draws as outlines.
fn outline_text(item: &mut Item) {
    match item {
        Item::Text(t) => t.font = None,
        Item::Group(g) => g.children.iter_mut().for_each(outline_text),
        Item::Fill(_) | Item::Image(_) => {}
    }
}

/// Calls `add` for each painted shape of `item`: where it can show in `clip`, and what it holds.
fn leaves_of(item: &Item, clip: Rect, set: &InkSet, notes: &PageNotes, add: &mut dyn FnMut(Rect, Leaf)) {
    fn walk(item: &Item, masked: Masked, clip: Rect, set: &InkSet, notes: &PageNotes, add: &mut dyn FnMut(Rect, Leaf)) {
        match item {
            Item::Fill(f) => add(f.path.bounding_box().intersect(clip), Leaf::paint(&f.paint, f.overprint, masked, set)),
            Item::Text(t) => add(t.outlines.bounding_box().intersect(clip), Leaf::paint(&t.paint, t.overprint, masked, set)),
            Item::Image(im) => {
                let bounds = im.transform.transform_rect_bbox(Rect::new(0.0, 0.0, 1.0, 1.0));
                add(bounds.intersect(clip), Leaf::image(im, masked, set, notes));
            }
            Item::Group(g) => {
                let clip = g.clip.as_ref().map_or(clip, |c| clip.intersect(c.bounding_box()));
                let masked = masked.within(g, notes);
                g.children.iter().for_each(|c| walk(c, masked, clip, set, notes, add));
            }
        }
    }
    walk(item, Masked::default(), clip, set, notes, add);
}

/// The rectangles of the flattened page's items on the page, and what shows in each.
fn pieces(list: &DisplayList, notes: &PageNotes, flat: &Flattened, trace: &Trace) -> Vec<Vec<(Rect, Piece)>> {
    let of = |(item, from): (&Item, &ItemTrace)| match from {
        ItemTrace::Fills(pieces) => fill_paths(item).iter().map(|p| p.bounding_box()).zip(pieces.iter().cloned()).collect(),
        ItemTrace::Kept => {
            let mut out = Vec::new();
            leaves_of(item, list.page, &list.inks, notes, &mut |bounds, leaf| out.push((bounds, Piece { leaf, overlap: false })));
            out
        }
    };
    flat.items.iter().zip(&trace.items).map(of).collect()
}

/// Makes the complex regions rectangles that show everything painted in them up to their place in
/// the painting order, and leaves out what they then cover: fills, kept items and earlier regions
/// wholly inside. Returns which of the remaining regions became rectangles: not those off the
/// page, nor any when `dpi` can't make a picture.
fn unclip(list: &DisplayList, notes: &PageNotes, flat: &mut Flattened, trace: &mut Trace, dpi: f32) -> Vec<bool> {
    if flat.complex.is_empty() || !(dpi.is_finite() && dpi > 0.0) {
        return vec![false; flat.complex.len()];
    }
    let mut shapes = Vec::new();
    for (i, item) in list.items.iter().enumerate() {
        leaves_of(item, list.page, &list.inks, notes, &mut |bounds, _| shapes.push((i, bounds)));
    }
    let bounds: Vec<Option<Rect>> = flat.items.iter().map(compose::bounds).collect();
    // What shows on the page: in its items, and in the regions as they were cut. Art that a
    // region doesn't show, because opaque art hides it there, is in neither.
    let pieces = pieces(list, notes, flat, trace);
    let regions: Vec<(Rect, RegionTrace)> = flat.complex.iter().map(|r| r.path.bounding_box()).zip(trace.complex.iter().cloned()).collect();
    // The rectangles so far that hold an overlap.
    let mut overlapping: Vec<Rect> = Vec::new();
    let mut covered = vec![false; flat.items.len()];
    let mut rects: Vec<Option<Rect>> = Vec::with_capacity(flat.complex.len());
    for (region, from) in flat.complex.iter_mut().zip(&mut trace.complex) {
        let Some(rect) = on_page(region.path.bounding_box(), list.page) else {
            rects.push(None);
            continue;
        };
        let mut items = BTreeSet::new();
        for (i, bounds) in &shapes {
            let before = trace.list.get(*i).is_some_and(|t| t.step < from.step || (t.step == from.step && t.cut));
            if before && on_page(*bounds, rect).is_some() {
                items.insert(*i);
            }
        }
        let painted = pieces.iter().take(region.at).flatten().map(|(bounds, piece)| (bounds, piece));
        let step = from.step;
        let cut = regions.iter().filter(|(_, r)| r.step <= step).map(|(bounds, r)| (bounds, &r.piece));
        for (_, piece) in painted.chain(cut).filter(|(bounds, _)| on_page(**bounds, rect).is_some()) {
            from.piece.join(piece);
        }
        for (covered, bounds) in covered.iter_mut().zip(&bounds).take(region.at) {
            *covered |= bounds.is_some_and(|b| inside(b, rect));
        }
        for earlier in &mut rects {
            if earlier.is_some_and(|r| inside(r, rect)) {
                // An empty rectangle marks a region a later one covers.
                *earlier = Some(Rect::ZERO);
            }
        }
        *region = ComplexRegion { path: rect.to_path(0.1), items: items.into_iter().collect(), ..region.clone() };
        from.piece.overlap |= overlapping.iter().any(|o| on_page(*o, rect).is_some());
        if from.piece.overlap {
            overlapping.push(rect);
        }
        rects.push(Some(rect));
    }

    // How many covered items come before each item.
    let before: Vec<usize> = std::iter::once(0)
        .chain(covered.iter().scan(0, |n, c| {
            *n += usize::from(*c);
            Some(*n)
        }))
        .collect();
    for region in &mut flat.complex {
        region.at -= before.get(region.at).copied().unwrap_or(0).min(region.at);
    }
    for (from, _) in trace.items.iter().zip(&covered).filter(|(_, c)| **c) {
        match from {
            ItemTrace::Kept => flat.report.kept = flat.report.kept.saturating_sub(1),
            ItemTrace::Fills(f) => flat.report.fills = flat.report.fills.saturating_sub(f.len()),
        }
    }
    let shown: Vec<bool> = rects.iter().map(|r| *r != Some(Rect::ZERO)).collect();
    keep(&mut flat.items, &mut covered.iter().map(|c| !c));
    keep(&mut trace.items, &mut covered.iter().map(|c| !c));
    keep(&mut flat.complex, &mut shown.iter().copied());
    keep(&mut trace.complex, &mut shown.iter().copied());
    keep(&mut rects, &mut shown.iter().copied());
    flat.report.complex_regions = flat.complex.len();
    rects.iter().map(Option::is_some).collect()
}

fn inside(inner: Rect, outer: Rect) -> bool {
    inner.x0 >= outer.x0 && inner.y0 >= outer.y0 && inner.x1 <= outer.x1 && inner.y1 <= outer.y1
}

/// Keeps the elements of `list` for which `which` says `true`.
fn keep<T>(list: &mut Vec<T>, which: &mut dyn Iterator<Item = bool>) {
    list.retain(|_| which.next().unwrap_or(true));
}

/// The settings of page `page` in `per_page`, else `settings`.
pub(super) fn settings_of<'s>(page: usize, settings: &'s FlattenSettings, per_page: &'s BTreeMap<usize, FlattenSettings>) -> &'s FlattenSettings {
    per_page.get(&page).unwrap_or(settings)
}
