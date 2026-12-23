//! Spot inks of flattened art turned into process color ([`SpotOverlaps`], [`OverLimit`]).
//!
//! Colors composite in the spot inks first and the result converts, so blend modes and overprint
//! give what they give without the conversion. The exception is a picture whose items name more
//! than [`MAX_SPOT_INKS`] spots: when it converts, it is painted in process color
//! ([`make_picture`]).

use std::collections::{BTreeSet, VecDeque};

use craft_pdf::interpret::color::CmykConversion;
use kurbo::{Affine, Rect, Shape as _};

use super::pdf::plain_group;
use super::policy::{FillTrace, FlattenSettings, OverLimit, Picture, Piece, SpotConversion, SpotOverlaps};
use super::raster::Rasterizer;
use super::write::WriteError;
use super::{ComplexRegion, DisplayList, FillItem, FillRule, GroupItem, ImageItem, ImageSpace, Item, Paint};
use crate::ink::{InkColor, InkId, InkSet, Overprint, Process};
use crate::plates::MAX_SPOT_INKS;

pub(super) fn is_spot(id: InkId) -> bool {
    id.index() >= Process::ALL.len()
}

/// `inks` with every spot ink printed as process color.
fn all_process(inks: &InkSet) -> InkSet {
    let mut inks = inks.clone();
    inks.set_all_to_process(true);
    inks
}

/// Decides which colors and pictures convert, converts the colors, and counts both.
pub(super) struct Spots<'a> {
    inks: &'a InkSet,
    process: InkSet,
    cms: &'a dyn CmykConversion,
    max: usize,
    overlaps: bool,
    over_limit: bool,
    names: BTreeSet<InkId>,
    refined: Refined,
    pub report: SpotConversion,
}

impl<'a> Spots<'a> {
    /// `max` is the most colorants a color of the output takes.
    pub fn new(inks: &'a InkSet, cms: &'a dyn CmykConversion, max: usize, settings: &FlattenSettings) -> Self {
        Self {
            inks,
            process: all_process(inks),
            cms,
            max,
            overlaps: settings.spot_overlaps == SpotOverlaps::ToProcess,
            over_limit: settings.over_limit == OverLimit::ToProcess,
            names: BTreeSet::new(),
            refined: Refined::default(),
            report: SpotConversion::default(),
        }
    }

    /// Whether anything can convert.
    pub fn may_convert(&self) -> bool {
        self.overlaps || self.over_limit
    }

    /// Whether a color that names the inks `named` and has ink of `inked`, an overlap or not,
    /// converts. One spot whose alternate has no process color keeps it from converting.
    fn wants(&self, named: &BTreeSet<InkId>, inked: &BTreeSet<InkId>, overlap: bool) -> bool {
        let mixed = self.overlaps && overlap && inked.iter().any(|id| is_spot(*id));
        let mut spots = named.iter().filter(|id| is_spot(**id)).peekable();
        (mixed || (self.over_limit && named.len() > self.max))
            && spots.peek().is_some()
            && spots.all(|id| self.process.spot_cmyk(*id, self.cms).is_some())
    }

    /// [`Self::wants`], and notes the spot inks when it does.
    fn converts(&mut self, named: &BTreeSet<InkId>, inked: &BTreeSet<InkId>, overlap: bool) -> bool {
        if !self.wants(named, inked, overlap) {
            return false;
        }
        for id in named.iter().filter(|id| is_spot(**id) && inked.contains(id)) {
            if self.names.insert(*id)
                && let Some(ink) = self.inks.get(*id)
            {
                self.report.names.push(ink.name().to_string());
                self.report.names.sort_unstable();
            }
        }
        true
    }

    /// Whether [`Self::picture`] converts a region that shows `piece`.
    pub fn converts_picture(&self, piece: &Piece) -> bool {
        self.wants(&picture_inks(piece), &piece.leaf.inks, piece.overlap)
    }

    /// Whether [`Self::fills`] converts region fill `fill`, which shows an overlap or not.
    pub fn converts_fill(&self, fill: &Item, overlap: bool) -> bool {
        match fill {
            Item::Fill(f) => self.converts_paint(&f.paint, overlap),
            _ => false,
        }
    }

    /// Whether [`Self::item`] converts something in `item`.
    pub fn converts_item(&self, item: &Item) -> bool {
        self.over_limit
            && match item {
                Item::Fill(f) => self.converts_paint(&f.paint, false),
                Item::Text(t) => self.converts_paint(&t.paint, false),
                Item::Image(im) => match &im.space {
                    ImageSpace::Inks(ids) => {
                        let inks = ids.iter().copied().collect();
                        self.wants(&inks, &inks, false)
                    }
                    _ => false,
                },
                Item::Group(g) => g.children.iter().any(|c| self.converts_item(c)),
            }
    }

    fn converts_paint(&self, paint: &Paint, overlap: bool) -> bool {
        let mut named = BTreeSet::new();
        named_inks(paint, &mut named);
        self.wants(&named, &inks_with_ink(paint), overlap)
    }

    /// The picture of a region that shows `piece`.
    pub fn picture(&mut self, piece: &Piece) -> bool {
        let converts = self.converts(&picture_inks(piece), &piece.leaf.inks, piece.overlap);
        self.report.regions += usize::from(converts);
        converts
    }

    /// Converts a region fill, or a group of them; `traces` and the result are per fill.
    pub fn fills(&mut self, item: &mut Item, traces: &[FillTrace]) -> Vec<bool> {
        let mut converted = Vec::with_capacity(traces.len());
        let fills = match item {
            Item::Group(g) => &mut g.children[..],
            fill => std::slice::from_mut(fill),
        };
        for (fill, trace) in fills.iter_mut().zip(traces) {
            let done = match fill {
                Item::Fill(f) => self.paint(&mut f.paint, &mut f.overprint, trace.overlap),
                _ => false,
            };
            self.report.regions += usize::from(done);
            converted.push(done);
        }
        converted
    }

    /// Converts the paints and images over the limit in an item outside the flattened art.
    pub fn item(&mut self, item: &mut Item) {
        if self.over_limit && self.kept(item) {
            self.report.items += 1;
        }
    }

    fn kept(&mut self, item: &mut Item) -> bool {
        // An overprinting item replaces every ink it names, also with none. Its process color leaves
        // the spots, and the process inks it has none of.
        let replaced = replaced_inks(item, self.max);
        let converted = match item {
            Item::Fill(FillItem { paint, overprint, .. }) => self.paint(paint, overprint, false),
            Item::Text(t) => self.paint(&mut t.paint, &mut t.overprint, false),
            Item::Image(im) => {
                let ImageSpace::Inks(ids) = &im.space else { return false };
                let inks = ids.iter().copied().collect();
                if !self.converts(&inks, &inks, false) {
                    return false;
                }
                let Some(done) = image_to_process(im, &self.process, self.cms) else { return false };
                *im = done;
                true
            }
            Item::Group(g) => g.children.iter_mut().fold(false, |any, c| self.kept(c) | any),
        };
        if converted && !replaced.is_empty() {
            let children = replaced.into_iter().chain([item.clone()]).collect();
            *item = Item::Group(GroupItem { children, ..plain_group(None) });
        }
        converted
    }

    fn paint(&mut self, paint: &mut Paint, overprint: &mut Overprint, overlap: bool) -> bool {
        // The writer counts the inks a color names, also those at no tint.
        let mut named = BTreeSet::new();
        named_inks(paint, &mut named);
        let inked = inks_with_ink(paint);
        if !self.converts(&named, &inked, overlap) {
            return false;
        }
        match paint {
            Paint::Solid(color) => *color = self.process.resolve(color, self.cms),
            Paint::Gradient { stops, .. } => {
                *stops = self.refined.stops(stops, &self.process, self.cms);
                stops.iter_mut().for_each(|(_, color)| *color = self.process.resolve(color, self.cms));
            }
        }
        // Process inks the color has none of stay as they are under it.
        overprint.nonzero |= overprint.fill;
        true
    }
}

/// How often the space between two stops is halved for [`refined_stops`].
const MAX_HALVINGS: u32 = 6;
/// How far a tint may be from the converted color between two stops: half a step of 8 bits.
const STOP_TOLERANCE: f32 = 0.5 / 255.0;

type Stops = Vec<(f32, InkColor)>;

/// The last gradients that went through [`refined_stops`] for one set of process inks: a tiling
/// pattern repeats the same few many times.
#[derive(Default)]
struct Refined(VecDeque<(Stops, Stops)>);

impl Refined {
    const KEPT: usize = 16;

    fn stops(&mut self, stops: &Stops, process: &InkSet, cms: &dyn CmykConversion) -> Stops {
        if let Some((_, refined)) = self.0.iter().find(|(from, _)| from == stops) {
            return refined.clone();
        }
        let refined = refined_stops(stops, process, cms);
        if self.0.len() == Self::KEPT {
            self.0.pop_front();
        }
        self.0.push_back((stops.clone(), refined.clone()));
        refined
    }
}

/// `stops` with more of them, for a gradient that is painted in the inks of `process`. Tints change
/// evenly between two stops, the process color they make doesn't, so stops are added where the
/// straight line between two would be off.
fn refined_stops(stops: &[(f32, InkColor)], process: &InkSet, cms: &dyn CmykConversion) -> Vec<(f32, InkColor)> {
    let convert = |color: &InkColor| process.resolve(color, cms).as_cmyk();
    let mut out: Vec<(f32, InkColor)> = Vec::with_capacity(stops.len());
    for (at, color) in stops {
        if let Some((from_at, from)) = out.last().cloned()
            && from_at < *at
        {
            add_stops((from_at, &from), (*at, color), &convert, MAX_HALVINGS, &mut out);
        }
        out.push((*at, color.clone()));
    }
    out
}

/// Adds the stops needed between two, which are left out, in order.
fn add_stops(
    a: (f32, &InkColor),
    b: (f32, &InkColor),
    convert: &dyn Fn(&InkColor) -> Option<[f32; 4]>,
    halvings: u32,
    out: &mut Vec<(f32, InkColor)>,
) {
    let Some(middle) = halvings.checked_sub(1).and_then(|_| between(a.1, b.1)) else { return };
    let (Some(from), Some(to)) = (convert(a.1), convert(b.1)) else { return };
    // The quarters too: a curve can cross the line in the middle.
    let on_line = [(between(a.1, &middle), 0.25), (Some(middle.clone()), 0.5), (between(&middle, b.1), 0.75)].iter().all(|(color, t)| {
        color
            .as_ref()
            .and_then(convert)
            .is_none_or(|at| at.iter().zip(from).zip(to).all(|((at, from), to)| (from + (to - from) * t - at).abs() <= STOP_TOLERANCE))
    });
    if on_line {
        return;
    }
    let half = (a.0 + b.0) / 2.0;
    add_stops(a, (half, &middle), convert, halvings - 1, out);
    out.push((half, middle.clone()));
    add_stops((half, &middle), b, convert, halvings - 1, out);
}

/// `item` with [`refined_stops`] in its gradients.
fn refine(item: &mut Item, refined: &mut Refined, process: &InkSet, cms: &dyn CmykConversion) {
    let paint = match item {
        Item::Fill(f) => &mut f.paint,
        Item::Text(t) => &mut t.paint,
        Item::Image(_) => return,
        Item::Group(g) => {
            let mask = g.mask.iter_mut().flat_map(|m| &mut m.group.children);
            return g.children.iter_mut().chain(mask).for_each(|c| refine(c, refined, process, cms));
        }
    };
    if let Paint::Gradient { stops, .. } = paint {
        *stops = refined.stops(stops, process, cms);
    }
}

/// The color halfway between two; `None` for one that isn't tints.
fn between(a: &InkColor, b: &InkColor) -> Option<InkColor> {
    let (InkColor::Tints(a), InkColor::Tints(b)) = (a, b) else { return None };
    let tint = |of: &[(InkId, f32)], id: InkId| of.iter().find(|(i, _)| *i == id).map_or(0.0, |(_, t)| *t);
    let ids: BTreeSet<InkId> = a.iter().chain(b).map(|(id, _)| *id).collect();
    Some(InkColor::Tints(ids.into_iter().map(|id| (id, (tint(a, id) + tint(b, id)) / 2.0)).collect()))
}

/// Fills of `item`'s shape that leave none of the inks it names, for an item that overprints:
/// each names at most `max`.
fn replaced_inks(item: &Item, max: usize) -> Vec<Item> {
    let mut named = BTreeSet::new();
    let (path, rule) = match item {
        Item::Fill(FillItem { path, rule, paint, overprint }) if overprint.fill => {
            named_inks(paint, &mut named);
            (path.clone(), *rule)
        }
        Item::Text(t) if t.overprint.fill => {
            named_inks(&t.paint, &mut named);
            (t.outlines.clone(), FillRule::NonZero)
        }
        Item::Image(im) if im.overprint.fill => {
            if let ImageSpace::Inks(ids) = &im.space {
                named.extend(ids);
            }
            (im.transform * Rect::new(0.0, 0.0, 1.0, 1.0).to_path(0.1), FillRule::NonZero)
        }
        _ => return Vec::new(),
    };
    let named: Vec<(InkId, f32)> = named.into_iter().map(|id| (id, 0.0)).collect();
    let overprint = Overprint { fill: true, stroke: true, nonzero: false };
    let clear = |inks: &[(InkId, f32)]| FillItem { path: path.clone(), rule, paint: Paint::Solid(InkColor::Tints(inks.to_vec())), overprint };
    named.chunks(max.max(1)).map(|inks| Item::Fill(clear(inks))).collect()
}

pub(super) fn named_inks(paint: &Paint, out: &mut BTreeSet<InkId>) {
    let mut add = |color: &InkColor| {
        if let InkColor::Tints(tints) = color {
            out.extend(tints.iter().map(|(id, _)| *id));
        }
    };
    match paint {
        Paint::Solid(color) => add(color),
        Paint::Gradient { stops, .. } => stops.iter().for_each(|(_, color)| add(color)),
    }
}

/// Adds the inks the fill, text or image `shape` names.
pub(super) fn shape_inks(shape: &Item, out: &mut BTreeSet<InkId>) {
    match shape {
        Item::Fill(f) => named_inks(&f.paint, out),
        Item::Text(t) => named_inks(&t.paint, out),
        Item::Image(ImageItem { space: ImageSpace::Inks(ids), .. }) => out.extend(ids),
        Item::Image(_) | Item::Group(_) => {}
    }
}

/// The inks `paint` has a tint of.
fn inks_with_ink(paint: &Paint) -> BTreeSet<InkId> {
    let colors: Vec<&InkColor> = match paint {
        Paint::Solid(color) => vec![color],
        Paint::Gradient { stops, .. } => stops.iter().map(|(_, c)| c).collect(),
    };
    let tints = colors.into_iter().filter_map(|c| if let InkColor::Tints(tints) = c { Some(tints) } else { None });
    tints.flatten().filter(|(_, t)| *t > 0.0).map(|(id, _)| *id).collect()
}

/// The inks that count for the limit of a picture: those it has. Past [`MAX_SPOT_INKS`] spots
/// those its art overprints at no tint count too, because they have to be separated.
fn picture_inks(piece: &Piece) -> BTreeSet<InkId> {
    let all: BTreeSet<InkId> = piece.leaf.inks.union(&piece.leaf.clears).copied().collect();
    if all.iter().filter(|id| is_spot(**id)).count() > MAX_SPOT_INKS { all } else { piece.leaf.inks.clone() }
}

/// Whether the fill, text or image `shape` overprints.
pub(super) fn overprints(shape: &Item) -> bool {
    let overprint = match shape {
        Item::Fill(f) => f.overprint,
        Item::Text(t) => t.overprint,
        Item::Image(im) => im.overprint,
        Item::Group(_) => return false,
    };
    overprint.fill || overprint.stroke
}

/// Whether overprinting `shape`, painted opaque with Normal blending, prints the right amounts over
/// ink that converted, whatever that is: a solid color that names only process inks, each at 100%.
/// They replace the ink under them either way, and no other plate changes.
pub(super) fn prints_right(shape: &Item) -> bool {
    let (paint, overprint) = match shape {
        Item::Fill(f) => (&f.paint, f.overprint),
        Item::Text(t) => (&t.paint, t.overprint),
        Item::Image(_) | Item::Group(_) => return false,
    };
    match paint {
        Paint::Solid(InkColor::None) => true,
        Paint::Solid(color @ InkColor::Tints(tints)) => {
            let skips_zero = overprint.nonzero && color.as_cmyk().is_some();
            tints.iter().filter(|(_, t)| !(skips_zero && *t <= 0.0)).all(|(id, t)| !is_spot(*id) && *t >= 1.0)
        }
        Paint::Solid(InkColor::All(_)) | Paint::Gradient { .. } => false,
    }
}

/// An image of inks as DeviceCMYK, its spot inks through their alternates in `process`; tints on
/// one plate combine as overlapping halftones ([`InkSet::resolve`]). `None` when an ink has no
/// process color.
fn image_to_process(im: &ImageItem, process: &InkSet, cms: &dyn CmykConversion) -> Option<ImageItem> {
    let ImageSpace::Inks(ids) = &im.space else { return None };
    let weights = ids.iter().map(|id| process.resolve(&InkColor::Tints(vec![(*id, 1.0)]), cms).as_cmyk()).collect::<Option<Vec<[f32; 4]>>>()?;
    let mut samples = Vec::with_capacity(im.samples.len() / ids.len().max(1) * 4);
    for px in im.samples.chunks_exact(ids.len().max(1)) {
        let mut paper = [1.0_f32; 4];
        for (v, weight) in px.iter().zip(&weights).filter(|(v, _)| **v > 0) {
            for (p, w) in paper.iter_mut().zip(weight) {
                *p *= 1.0 - f32::from(*v) / 255.0 * w;
            }
        }
        samples.extend(paper.map(|p| ((1.0 - p) * 255.0).round().clamp(0.0, 255.0) as u8));
    }
    Some(ImageItem { space: ImageSpace::Cmyk, samples: samples.into(), jpeg: None, ..im.clone() })
}

/// `im` without its inks other than `only`; `None` when no ink is left.
fn only_inks(im: ImageItem, only: &BTreeSet<InkId>) -> Option<ImageItem> {
    let ImageSpace::Inks(ids) = &im.space else { return Some(im) };
    let keep: Vec<usize> = ids.iter().enumerate().filter(|(_, id)| only.contains(id)).map(|(i, _)| i).collect();
    if keep.len() == ids.len() {
        return Some(im);
    }
    let kept: Vec<InkId> = keep.iter().filter_map(|&i| ids.get(i)).copied().collect();
    let samples: Vec<u8> = im.samples.chunks_exact(ids.len()).flat_map(|px| keep.iter().filter_map(|&i| px.get(i))).copied().collect();
    (!kept.is_empty()).then(|| ImageItem { space: ImageSpace::Inks(kept), samples: samples.into(), ..im.clone() })
}

/// The picture of `region`, made as `how` says.
pub(super) fn make_picture(
    raster: &mut Rasterizer<'_>,
    list: &DisplayList,
    cms: &dyn CmykConversion,
    region: &ComplexRegion,
    how: &Picture,
) -> Result<Option<ImageItem>, WriteError> {
    // The region painted with `inks`, for one whose items name more spot inks than are separated.
    let with = |raster: &mut Rasterizer<'_>, inks: InkSet| {
        let mut items: Vec<Item> = region.items.iter().filter_map(|&i| list.items.get(i)).cloned().collect();
        let mut refined = Refined::default();
        items.iter_mut().for_each(|item| refine(item, &mut refined, &inks, cms));
        let region = ComplexRegion { items: (0..items.len()).collect(), ..region.clone() };
        raster.region_of(&DisplayList { page: list.page, inks, items }, &region, how.dpi)
    };
    let shown = |im| match &how.only {
        Some(only) => only_inks(im, only),
        None => Some(im),
    };
    let made = match raster.region_at(region, how.dpi) {
        Ok(Some(im)) if how.to_process => Some(image_to_process(&im, &all_process(&list.inks), cms).unwrap_or(im)),
        Ok(made) => made.and_then(shown),
        // In process color an overprinting spot ink replaces the process inks it converts to.
        Err(WriteError::SpotInks { .. }) if how.to_process => with(raster, all_process(&list.inks))?,
        // The spot inks of art that doesn't show can take any color.
        Err(e @ WriteError::SpotInks { .. }) => match &how.only {
            Some(only) => {
                let mut inks = list.inks.clone();
                let hidden: Vec<InkId> =
                    inks.iter().map(|(id, _)| id).filter(|id| is_spot(*id) && !only.contains(id) && !how.clears.contains(id)).collect();
                for id in hidden {
                    inks.set_to_process(id, true);
                }
                with(raster, inks)?.and_then(shown)
            }
            None => return Err(e),
        },
        Err(e) => return Err(e),
    };
    Ok(made.or_else(|| how.fills_rect.then(|| paper(region.path.bounding_box()))))
}

/// An image over `rect` that prints no ink and covers what is under it.
fn paper(rect: Rect) -> ImageItem {
    ImageItem {
        space: ImageSpace::Cmyk,
        size: (1, 1),
        samples: vec![0; 4].into(),
        transform: Affine::new([rect.width(), 0.0, 0.0, rect.height(), rect.x0, rect.y0]),
        smask: None,
        overprint: Overprint::default(),
        jpeg: None,
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::CmsConversion;
    use crate::ink::{Alternate, Ink, Spot};

    /// Two spots of cyan that grow while a third fades: the cyan crosses the straight line in the
    /// middle, and is off at the quarters.
    #[test]
    fn a_curve_that_crosses_the_line_in_the_middle_gets_stops() {
        let mut inks = InkSet::new();
        let spots: Vec<InkId> = (0..3)
            .map(|i| {
                inks.add(Ink::Spot(Spot { name: format!("Cyan {i}"), alternate: Alternate::Cmyk([1.0, 0.0, 0.0, 0.0]), solidity: None })).unwrap()
            })
            .collect();
        let color = |tints: [f32; 3]| InkColor::Tints(spots.iter().copied().zip(tints).collect());
        let (process, cms) = (all_process(&inks), CmsConversion::fogra39());
        let cyan = |color: &InkColor| process.resolve(color, &cms).as_cmyk().unwrap()[0];
        let at = |t: f32| color([t, t, 2.0 / 3.0 * (1.0 - t)]);
        let stops = refined_stops(&[(0.0, at(0.0)), (1.0, at(1.0))], &process, &cms);
        for i in 0..=100_u8 {
            let t = f32::from(i) / 100.0;
            let next = stops.iter().position(|(o, _)| *o >= t).unwrap().max(1);
            let ((a, from), (b, to)) = (&stops[next - 1], &stops[next]);
            let drawn = cyan(from) + (cyan(to) - cyan(from)) * (t - a) / (b - a);
            assert!((drawn - cyan(&at(t))).abs() <= 2.0 * STOP_TOLERANCE, "at {t}: {drawn}, expected {}", cyan(&at(t)));
        }
    }
}
