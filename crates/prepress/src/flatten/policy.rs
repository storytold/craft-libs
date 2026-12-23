//! How a page is flattened beyond [`FlattenOptions`](super::FlattenOptions), applied around
//! [`flatten`](super::flatten): the settings, what the cutting records for them ([`Cut`]), and
//! [`prepare`], which turns a page's display list into what is written and the region list of the
//! report. With the default settings the page is what [`flatten`](super::flatten) makes of it.

use std::collections::{BTreeMap, BTreeSet};

use craft_pdf::interpret::color::CmykConversion;
use craft_pdf::write::backend::configure::PdfVersion;
use kurbo::{BezPath, Rect, Shape as _};

use super::compose::{self, flatten_cut};
use super::geom;
use super::notes::PageNotes;
use super::process::{self, Spots};
use super::raster::picture_ppi;
use super::write::max_colorants;
use super::{
    BlendMode, ComplexReason, ComplexRegion, DisplayList, FillRule, FlattenError, FlattenOptions, FlattenSweepLimits, Flattened, GradientGeometry,
    GroupItem, ImageItem, ImageSpace, Item, Mask, MaskKind, Paint,
};
use crate::ink::{InkColor, InkId, InkSet, Overprint, Process};
use crate::plates::{Blending, MAX_SPOT_INKS};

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
    /// mask. In a group that becomes a picture whole because it has too much art, or art that can't
    /// be cut, such art can count where other art hides it.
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
    ///
    /// Hidden art can count for the picture's resolution and inks. The search for it looks for one
    /// opaque shape outside any clip that covers all of the art's bounding box in the rectangle. Art
    /// hidden in another way can count, and so can hidden art of a group that becomes a picture
    /// whole, and all of it on a page with too much art to compare.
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
///
/// Paints under any radial gradient, or under an image with a soft mask, count as showing through it,
/// also where it covers them. A spot ink that shows alone there can become process color without
/// need.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum SpotOverlaps {
    /// They stay spot inks.
    #[default]
    Keep,
    /// The composited color moves into the process inks through each spot's alternate color.
    ///
    /// With [`Blending::PageGroup`], a picture also counts the paints that overprinting paints of an
    /// isolated group hide.
    ///
    /// An opaque item that lies over the overlap and overprints it is painted over the converted
    /// color as it is. See [`PageRegions::overprints`] for what that can change.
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
    /// The spot inks of that color or picture become process color, in kept items too. A picture
    /// counts the inks of the art that shows in it. Where that art is in a group that blends with
    /// Difference or Exclusion, the four process inks count too, and with [`Blending::OnPaper`]
    /// every spot its items name, because these modes can make ink where neither side has any. They
    /// count also where nothing is under the group. A group that becomes a picture whole because it
    /// has too much art, or art that can't be cut, can count art that doesn't show too, and so can
    /// any art under a radial gradient or under an image with a soft mask. With
    /// [`Blending::PageGroup`], a picture also counts art that overprinting paints of an isolated
    /// group hide.
    ///
    /// A picture that converts and whose items name more than
    /// [`MAX_SPOT_INKS`](crate::MAX_SPOT_INKS) spots is painted in process color from the start,
    /// so blend modes in it act on process color.
    ///
    /// Overprinting art above and below that color can then print another amount of ink
    /// ([`PageRegions::overprints`]).
    ///
    /// A kept gradient or image that overprints then replaces every process ink under it, also
    /// those it has none of: a PDF has no nonzero overprint for them (ISO 32000-1, 8.6.7).
    ToProcess,
}

/// The regions of a flattened page and its spot inks that became process color.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct PageRegions {
    /// The regions on the page, in painting order; none for a page where nothing had to be cut.
    pub regions: Vec<FlatRegion>,
    /// Spot inks converted by [`FlattenSettings::spot_overlaps`] and
    /// [`FlattenSettings::over_limit`].
    pub spots: SpotConversion,
    /// The overprinting art that may print a wrong amount of ink, because spot inks under it, or
    /// its own, became process color. Empty when none did, on a page of up to
    /// [`MAX_SPOT_INKS`](crate::MAX_SPOT_INKS) spots.
    ///
    /// Art that is cut into regions composites before the conversion and prints right; that is all
    /// transparent art, also where it overprints. Other art is painted over the converted plates as
    /// it is, and overprint works on those: it replaces the inks it names and leaves the others.
    ///
    /// - Naming a converted spot, at any tint, leaves the process ink that spot became. 20% of a
    ///   spot over 100% of it prints both, instead of 20%.
    /// - Naming a process ink at less than 100% also replaces what the spot had added to its plate.
    ///   Gradients and images name all the inks of their color space, also those at no tint.
    /// - Art that converts itself replaces the process inks under it, instead of adding to them:
    ///   those its color has when it is a solid color, else all four.
    /// - A picture on a page of more than [`MAX_SPOT_INKS`](crate::MAX_SPOT_INKS) spots can be
    ///   painted in process color from the start. An overprinting spot replaces all four process
    ///   inks in it.
    ///
    /// The list has every other overprinting shape that touches converted art, or any art when it converts
    /// itself, except for solid colors that name only process inks, each at 100%, such as black
    /// text: those print right. In the last case it has every overprinting shape that touches the
    /// picture. Boxes are compared, with a point to spare, so it can name art that prints right. On
    /// a page with too much art to compare it has all overprinting art.
    pub overprints: Vec<ConvertedOverprint>,
}

/// Overprinting art over spot inks that became process color ([`PageRegions::overprints`]).
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct ConvertedOverprint {
    /// The bounding rectangle of the shape, text run or image on the page, in page space.
    pub rect: Rect,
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
    /// The inks it changes where it has none of them: those it overprints at no tint.
    pub clears: BTreeSet<InkId>,
    /// Nothing under it in its group shows.
    pub hides: bool,
    /// In a knockout group, plates clear what is under all of its shape. They don't under an image
    /// with a soft mask, an image that overprints, or the parts of its shape a radial gradient
    /// leaves empty.
    pub knocks_out: bool,
    /// See [`Around::makes_ink`].
    pub makes_ink: bool,
}

/// What the groups around an item do.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Around {
    /// One has a soft mask.
    pub mask: bool,
    /// One has a soft mask that changes gradually ([`mask_fades`]).
    pub fades: bool,
    /// One blends with Difference or Exclusion. Only these modes make ink where neither side has
    /// any.
    pub makes_ink: bool,
}

impl Around {
    /// For the children of `group`, itself inside `self`.
    pub fn within(self, group: &GroupItem, notes: &PageNotes) -> Self {
        let mask = group.mask.as_deref();
        Self {
            mask: self.mask || mask.is_some(),
            fades: self.fades || mask.is_some_and(|m| mask_fades(m, notes)),
            makes_ink: self.makes_ink || matches!(group.blend, BlendMode::Difference | BlendMode::Exclusion),
        }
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
    // A transfer function that leaves two values makes steps of any change.
    let steps = mask.transfer.as_ref().is_some_and(|t| t.iter().collect::<BTreeSet<_>>().len() <= 2);
    !steps && mask.group.children.iter().any(|c| changes(c, mask.kind == MaskKind::Luminosity, notes))
}

impl Leaf {
    /// Of the fill, text or image `shape`, inside the groups `around`.
    fn of(shape: &Item, around: Around, set: &InkSet, notes: &PageNotes) -> Self {
        match shape {
            Item::Fill(f) => Self::paint(&f.paint, f.overprint, around, set),
            Item::Text(t) => Self::paint(&t.paint, t.overprint, around, set),
            Item::Image(im) => Self::image(im, around, set, notes),
            Item::Group(_) => Self::default(),
        }
    }

    /// Of `paint`, inside the groups `around`.
    pub fn paint(paint: &Paint, overprint: Overprint, around: Around, set: &InkSet) -> Self {
        let mut inks = BTreeSet::new();
        let (mut gradient, mut whole) = (false, true);
        match paint {
            Paint::Solid(color) => color_inks(color, set, &mut inks),
            Paint::Gradient { stops, geometry } => {
                gradient = true;
                whole = fills_plane(geometry);
                stops.iter().for_each(|(_, color)| color_inks(color, set, &mut inks));
            }
        }
        let mut clears = BTreeSet::new();
        if overprint.fill {
            process::named_inks(paint, &mut clears);
            clears.retain(|id| !inks.contains(id));
        }
        let reach = Reach { gradient, image: false, soft_mask: around.mask };
        Self { reach, fades: around.fades, inks, clears, hides: whole && !overprint.fill, knocks_out: whole, makes_ink: around.makes_ink }
    }

    pub fn image(im: &ImageItem, around: Around, set: &InkSet, notes: &PageNotes) -> Self {
        let shading = notes.is_shading(&im.samples);
        // An image has the inks its samples have, not all its color space names.
        let (named, empty) = match &im.space {
            ImageSpace::Gray => (vec![InkId::process(Process::Black)], Some(255)),
            ImageSpace::Rgb => (Process::ALL.map(InkId::process).into(), None),
            ImageSpace::Cmyk => (Process::ALL.map(InkId::process).into(), Some(0)),
            ImageSpace::Inks(ids) => (ids.clone(), Some(0)),
        };
        let used = empty.map_or_else(|| vec![true; named.len()], |empty| notes.used_channels(&im.samples, named.len(), empty));
        let (mut inks, mut clears) = (BTreeSet::new(), BTreeSet::new());
        for (id, used) in named.into_iter().zip(used).filter(|(id, _)| set.get(*id).is_some()) {
            if used {
                inks.insert(id);
            } else if im.overprint.fill {
                clears.insert(id);
            }
        }
        // A shading's alpha is the shape it paints; a placed image's is a soft mask.
        let reach = Reach { gradient: shading, image: !shading, soft_mask: around.mask || (im.smask.is_some() && !shading) };
        let fades = around.fades || im.smask.as_ref().is_some_and(|a| notes.is_fading(a));
        let whole = im.smask.is_none() && !im.overprint.fill;
        Self { reach, fades, inks, clears, hides: whole, knocks_out: whole, makes_ink: around.makes_ink }
    }

    pub fn join(&mut self, other: &Self) {
        self.reach.gradient |= other.reach.gradient;
        self.reach.image |= other.reach.image;
        self.reach.soft_mask |= other.reach.soft_mask;
        self.fades |= other.fades;
        self.inks.extend(&other.inks);
        self.clears.extend(&other.clears);
        self.makes_ink |= other.makes_ink;
    }

    /// Whether [`Self::join`] with `other` changes nothing.
    fn holds(&self, other: &Self) -> bool {
        let (a, b) = (self.reach, other.reach);
        (a.gradient || !b.gradient)
            && (a.image || !b.image)
            && (a.soft_mask || !b.soft_mask)
            && (self.fades || !other.fades)
            && (self.makes_ink || !other.makes_ink)
            && other.inks.is_subset(&self.inks)
            && other.clears.is_subset(&self.clears)
    }

    /// Whether [`FlattenSettings::gradient_dpi`] is for it.
    fn is_smooth(&self) -> bool {
        self.reach.gradient || self.fades
    }

    fn has_spot(&self) -> bool {
        self.inks.iter().any(|id| process::is_spot(*id))
    }
}

/// Whether a gradient extended at both ends surely paints everywhere. A radial one never counts: it
/// leaves a part empty when neither circle is inside the other, and where the circles touch or
/// nearly do, the renderer's rounding decides.
fn fills_plane(geometry: &GradientGeometry) -> bool {
    match geometry {
        GradientGeometry::Axial { start, end, transform, .. } => {
            start != end && start.is_finite() && end.is_finite() && transform.is_finite() && transform.determinant() != 0.0
        }
        GradientGeometry::Radial { .. } => false,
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
    pub trace: Trace,
}

impl<'a> Cut<'a> {
    pub fn new(limits: FlattenSweepLimits, notes: &'a PageNotes) -> Self {
        Self { limits, notes, blending: Blending::default(), smooth_apart: false, spots_apart: false, trace: Trace::default() }
    }

    /// Regions of one class merge where they touch. Classes are painted in ascending order.
    pub fn class(&self, region: &RegionTrace) -> (bool, bool) {
        (self.smooth_apart && !region.piece.leaf.is_smooth(), self.spots_apart && region.piece.overlap)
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
    /// A region fill, or a group of them.
    Fills(Vec<FillTrace>),
}

#[derive(Clone, Debug, Default)]
pub(super) struct FillTrace {
    /// The fill shows an overlap ([`Piece::overlap`]).
    pub overlap: bool,
    /// What a picture of its place shows ([`FlattenSettings::clip_regions`]), which can be more.
    pub piece: Piece,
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
    /// Inks that art in the region overprints at no tint.
    pub clears: BTreeSet<InkId>,
}

/// How far apart, in points, the boxes of two shapes can be and count as touching: more than
/// anti-aliasing, a hairline and the rounding of a file's coordinates add to them.
const TOUCHES: f64 = 1.0;

/// Comparisons of two boxes [`overprints`] makes on a page.
const MAX_BOX_TESTS: usize = 500_000_000;

/// The overprinting art of the page that isn't sure to print the right amounts
/// ([`PageRegions::overprints`]).
fn overprints(list: &DisplayList, spots: &Spots<'_>, flat: &Flattened, trace: &Trace, tests: usize) -> Vec<ConvertedOverprint> {
    if !spots.may_convert() {
        return Vec::new();
    }
    compared_overprints(list, spots, flat, trace, tests).unwrap_or_else(|| {
        // More art than can be compared: all that overprints.
        let mut all = Vec::new();
        for item in &list.items {
            shapes_of(item, list.page, true, &mut |shape, area, _| {
                all.extend(shown_box(shape, area).filter(|_| process::overprints(shape)).map(|rect| ConvertedOverprint { rect }));
            });
        }
        all
    })
}

/// [`overprints`] by comparing boxes; `None` when that takes more than `tests` comparisons.
fn compared_overprints(list: &DisplayList, spots: &Spots<'_>, flat: &Flattened, trace: &Trace, tests: usize) -> Option<Vec<ConvertedOverprint>> {
    let mut found = Vec::new();
    let mut left = Some(tests);
    let mut touch = |under: &[Rect], rect: Rect| {
        left = left.and_then(|n| n.checked_sub(under.len()));
        left.is_some() && under.iter().any(|b| touches(*b, rect))
    };
    let past_limit = list.inks.iter().filter(|(id, _)| process::is_spot(*id)).count() > MAX_SPOT_INKS;
    // The boxes of the art so far, from the bottom up, and of what converts or may.
    let (mut art, mut converted) = (Vec::new(), Vec::new());
    let mut complex = flat.complex.iter().zip(&trace.complex).peekable();
    for at in 0..=flat.items.len() {
        while let Some((region, from)) = complex.next_if(|(r, _)| r.at <= at) {
            let bounds = region.path.bounding_box();
            art.push(bounds);
            if past_limit || spots.converts_picture(&from.piece) {
                converted.push(bounds);
            }
        }
        let Some((item, from)) = flat.items.get(at).zip(trace.items.get(at)) else { continue };
        if let ItemTrace::Fills(traces) = from {
            for ((fill, trace), path) in region_fills(item).iter().zip(traces).zip(fill_paths(item)) {
                art.push(path.bounding_box());
                if spots.converts_fill(fill, trace.overlap) {
                    converted.push(path.bounding_box());
                }
            }
            continue;
        }
        shapes_of(item, list.page, true, &mut |shape, area, plain| {
            let Some(rect) = shown_box(shape, area) else { return };
            let converts = spots.converts_item(shape);
            if process::overprints(shape) {
                let under = if converts {
                    &art[..]
                } else if plain && process::prints_right(shape) {
                    &[]
                } else {
                    &converted[..]
                };
                if touch(under, rect) {
                    found.push(ConvertedOverprint { rect });
                }
            }
            art.push(rect);
            if converts {
                converted.push(rect);
            }
        });
    }
    if past_limit {
        let kept: BTreeSet<[u64; 4]> = found.iter().map(|o| bits(o.rect)).collect();
        let pictures: Vec<Rect> = flat.complex.iter().map(|r| r.path.bounding_box()).collect();
        let painted: BTreeSet<usize> = flat.complex.iter().flat_map(|r| r.items.iter().copied()).collect();
        for item in painted.iter().filter_map(|&i| list.items.get(i)) {
            shapes_of(item, list.page, true, &mut |shape, area, _| {
                let Some(rect) = shown_box(shape, area).filter(|r| process::overprints(shape) && !kept.contains(&bits(*r))) else { return };
                if touch(&pictures, rect) {
                    found.push(ConvertedOverprint { rect });
                }
            });
        }
    }
    left.map(|_| found)
}

/// The box of what `shape` can show in `area`. A shape without an area can still paint a hairline.
fn shown_box(shape: &Item, area: Rect) -> Option<Rect> {
    let bounds = compose::bounds(shape)?;
    if !bounds.is_finite() {
        return Some(area);
    }
    touches(bounds, area).then(|| {
        let r = bounds.abs();
        let x = |v: f64| v.clamp(area.x0.min(area.x1), area.x1.max(area.x0));
        let y = |v: f64| v.clamp(area.y0.min(area.y1), area.y1.max(area.y0));
        Rect::new(x(r.x0), y(r.y0), x(r.x1), y(r.y1))
    })
}

fn bits(r: Rect) -> [u64; 4] {
    [r.x0, r.y0, r.x1, r.y1].map(f64::to_bits)
}

/// Whether two boxes are at most [`TOUCHES`] apart. Boxes that aren't numbers touch everything.
fn touches(a: Rect, b: Rect) -> bool {
    let apart = |low: f64, high: f64| low > high + TOUCHES;
    !(apart(a.x0, b.x1) || apart(b.x0, a.x1) || apart(a.y0, b.y1) || apart(b.y0, a.y1))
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
    let smooth_apart = settings.gradient().is_some_and(|dpi| dpi != line_dpi);
    let mut cut = Cut { blending: settings.blending, smooth_apart, spots_apart, ..Cut::new(*limits, notes) };
    let mut flat = flatten_cut(list, &settings.cut, &mut cut)?;
    let mut trace = cut.trace;
    let asked = |t: &RegionTrace| if t.piece.leaf.is_smooth() { gradient_dpi } else { line_dpi };
    let filled = if settings.clip_regions { vec![false; flat.complex.len()] } else { unclip(list, notes, &mut flat, &mut trace, &asked) };
    let mut spots = Spots::new(&list.inks, cms, max_colorants(version), settings);
    if spots.may_convert() {
        count_made_ink(list, settings.blending, &flat, &mut trace);
    }
    let overprints = overprints(list, &spots, &flat, &trace, MAX_BOX_TESTS);
    if settings.outline_text && flat.report.flattened > 0 {
        flat.items.iter_mut().for_each(outline_text);
    }

    let mut fills = Vec::new();
    for (item, from) in flat.items.iter_mut().zip(&trace.items) {
        match from {
            ItemTrace::Kept => spots.item(item),
            ItemTrace::Fills(traces) => fills.push(spots.fills(item, traces)),
        }
    }

    let mut regions = Vec::new();
    let mut pictures = Vec::with_capacity(flat.complex.len());
    let mut complex = flat.complex.iter().zip(&trace.complex).zip(filled).peekable();
    let mut fills = fills.into_iter();
    for at in 0..=flat.items.len() {
        while let Some(((region, from), fills_rect)) = complex.next_if(|((r, _), _)| r.at <= at) {
            let to_process = spots.picture(&from.piece);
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
            pictures.push(Picture { dpi: asked_ppi, to_process, fills_rect, only, clears: from.piece.leaf.clears.clone() });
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
    Ok(Prepared { flat, pictures, regions: PageRegions { regions, spots: spots.report, overprints } })
}

/// Adds the inks a picture has from Difference and Exclusion where art they blend shows in its
/// region. They make ink on every plate the picture has, also those no paint has ink of: the
/// process plates, and those of the spots its items name. In the page group these modes act as
/// Normal on spots.
fn count_made_ink(list: &DisplayList, blending: Blending, flat: &Flattened, trace: &mut Trace) {
    let mut named: BTreeMap<usize, BTreeSet<InkId>> = BTreeMap::new();
    for (region, from) in flat.complex.iter().zip(&mut trace.complex).filter(|(_, from)| from.piece.leaf.makes_ink) {
        let inks = &mut from.piece.leaf.inks;
        inks.extend(Process::ALL.map(InkId::process));
        if blending == Blending::PageGroup {
            continue;
        }
        for (i, item) in region.items.iter().filter_map(|&i| Some((i, list.items.get(i)?))) {
            let names = named.entry(i).or_insert_with(|| {
                let mut names = BTreeSet::new();
                shapes_of(item, list.page, true, &mut |shape, _, _| process::shape_inks(shape, &mut names));
                names
            });
            inks.extend(&*names);
        }
    }
}

/// The part of `rect` on the page, if it has an area.
fn on_page(rect: Rect, page: Rect) -> Option<Rect> {
    let r = rect.intersect(page);
    (r.is_finite() && r.width() > 0.0 && r.height() > 0.0).then_some(r)
}

/// A region fill, or the group of them that shows a text, as a list.
fn region_fills(item: &Item) -> &[Item] {
    match item {
        Item::Group(g) => &g.children,
        fill => std::slice::from_ref(fill),
    }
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

/// Calls `add` for each fill, text and image of `item`: the shape, the box of the clips around it,
/// and whether no group around it does more than clip.
fn shapes_of(item: &Item, clip: Rect, plain: bool, add: &mut dyn FnMut(&Item, Rect, bool)) {
    match item {
        Item::Group(g) => {
            let clip = g.clip.as_ref().map_or(clip, |c| clip.intersect(c.bounding_box()));
            let plain = plain && compose::is_plain(item);
            g.children.iter().for_each(|c| shapes_of(c, clip, plain, add));
        }
        shape => add(shape, clip, plain),
    }
}

/// A painted shape of an item.
struct Shown {
    path: BezPath,
    rule: FillRule,
    /// Its box, inside those of the clips around it.
    bounds: Rect,
    leaf: Leaf,
}

impl Shown {
    /// `path` inside the box `clip`.
    fn new(path: BezPath, rule: FillRule, clip: Rect, leaf: Leaf) -> Self {
        Self { bounds: path.bounding_box().intersect(clip), path, rule, leaf }
    }
}

/// Calls `add` for each painted shape of `item`, which shows inside `clip`.
fn leaves_of(item: &Item, clip: Rect, set: &InkSet, notes: &PageNotes, add: &mut dyn FnMut(Shown)) {
    fn walk(item: &Item, around: Around, clip: Rect, clipped: bool, set: &InkSet, notes: &PageNotes, add: &mut dyn FnMut(Shown)) {
        let (path, rule) = match item {
            Item::Fill(f) => (f.path.clone(), f.rule),
            Item::Text(t) => (t.outlines.clone(), FillRule::NonZero),
            Item::Image(im) => (im.transform * Rect::new(0.0, 0.0, 1.0, 1.0).to_path(0.1), FillRule::NonZero),
            Item::Group(g) => {
                let inner = g.clip.as_ref().map_or(clip, |c| clip.intersect(c.bounding_box()));
                let around = around.within(g, notes);
                g.children.iter().for_each(|c| walk(c, around, inner, clipped || g.clip.is_some(), set, notes, add));
                return;
            }
        };
        let leaf = Leaf::of(item, around, set, notes);
        // A clip can leave open what the shape would hide.
        let leaf = Leaf { hides: leaf.hides && !clipped, ..leaf };
        add(Shown::new(path, rule, clip, leaf));
    }
    walk(item, Around::default(), clip, false, set, notes, add);
}

/// A part of the flattened page and what shows in it.
struct Part {
    /// Its place in the painting order, as [`ComplexRegion::at`], and the step it is painted in.
    at: usize,
    step: usize,
    shape: Shown,
    overlap: bool,
}

/// The parts of the flattened page, from the bottom up: its regions as they were cut, and the
/// shapes of its kept items.
fn parts(list: &DisplayList, notes: &PageNotes, flat: &Flattened, trace: &Trace) -> Vec<Part> {
    let region = |path: &BezPath, piece: &Piece| Shown::new(path.clone(), FillRule::NonZero, list.page, Leaf { hides: false, ..piece.leaf.clone() });
    let mut out = Vec::new();
    let mut complex = flat.complex.iter().zip(&trace.complex).peekable();
    for at in 0..=flat.items.len() {
        while let Some((r, from)) = complex.next_if(|(r, _)| r.at <= at) {
            out.push(Part { at: r.at, step: from.step, shape: region(&r.path, &from.piece), overlap: from.piece.overlap });
        }
        // An item is under the regions that come after it.
        let above = at + 1;
        match flat.items.get(at).zip(trace.items.get(at)) {
            Some((item, ItemTrace::Fills(traces))) => {
                let fills = fill_paths(item).into_iter().zip(traces.iter().map(|t| &t.piece));
                out.extend(fills.map(|(path, piece)| Part { at: above, step: 0, shape: region(path, piece), overlap: piece.overlap }));
            }
            Some((item, ItemTrace::Kept)) => {
                leaves_of(item, list.page, &list.inks, notes, &mut |shape| out.push(Part { at: above, step: 0, shape, overlap: false }));
            }
            None => {}
        }
    }
    out
}

/// The work [`shown_in`] does on a page to find art that other art hides: one per comparison of
/// two boxes, [`PATH_WORK`] per element of a path. Past it, hidden art counts as if it showed.
const MAX_HIDDEN_WORK: usize = 100_000_000;
const PATH_WORK: usize = 10;

/// Takes `work` from what is `left`. Returns whether there was enough.
fn spend(left: &mut usize, work: usize) -> bool {
    let rest = left.checked_sub(work);
    *left = rest.unwrap_or(0);
    rest.is_some()
}

fn path_work(path: &BezPath) -> usize {
    path.elements().len().saturating_mul(PATH_WORK)
}

/// Whether one of `over` paints all of `area`, as far as the work `left` allows to tell.
fn hidden(over: &[&Shown], area: Rect, left: &mut usize) -> bool {
    for o in over {
        if !spend(left, 1) {
            return false;
        }
        let near = o.bounds.inflate(geom::DEFAULT_SLIVER, geom::DEFAULT_SLIVER);
        if inside(area, near) && spend(left, path_work(&o.path)) && geom::fills(&o.path, o.rule, area) {
            return true;
        }
    }
    false
}

/// What shows of `parts` in `rect`, for a picture painted at `at` in step `step`. Art that one
/// opaque kept shape hides there is left out, while there is work `left` ([`MAX_HIDDEN_WORK`]).
fn shown_in(parts: &[Part], rect: Rect, at: usize, step: usize, left: &mut usize) -> Piece {
    let mut piece = Piece::default();
    let mut over: Vec<&Shown> = Vec::new();
    for part in parts.iter().rev().filter(|p| p.at <= at && p.step <= step) {
        let shape = &part.shape;
        let Some(area) = on_page(shape.bounds, rect) else { continue };
        // Art that adds nothing to what shows needs no look at whether it shows.
        if !(piece.leaf.holds(&shape.leaf) && (piece.overlap || !part.overlap)) {
            let reaches = !spend(left, path_work(&shape.path)) || geom::reaches(&shape.path, shape.rule, area);
            if !reaches || hidden(&over, area, left) {
                continue;
            }
            piece.join(&Piece { leaf: shape.leaf.clone(), overlap: part.overlap });
        }
        if shape.leaf.hides {
            over.push(shape);
        }
    }
    piece
}

/// Makes the complex regions rectangles that show everything painted in them up to their place in
/// the painting order, and leaves out what they then cover: fills, kept items and earlier regions
/// wholly inside. Returns which of the remaining regions became rectangles: not those off the
/// page, nor those `dpi` gives no resolution for a picture.
fn unclip(list: &DisplayList, notes: &PageNotes, flat: &mut Flattened, trace: &mut Trace, dpi: &dyn Fn(&RegionTrace) -> f32) -> Vec<bool> {
    if flat.complex.is_empty() {
        return Vec::new();
    }
    let mut shapes = Vec::new();
    for (i, item) in list.items.iter().enumerate() {
        leaves_of(item, list.page, &list.inks, notes, &mut |shape| shapes.push((i, shape.bounds)));
    }
    let bounds: Vec<Option<Rect>> = flat.items.iter().map(compose::bounds).collect();
    let parts = parts(list, notes, flat, trace);
    let mut left = MAX_HIDDEN_WORK;
    // The rectangles so far that hold an overlap.
    let mut overlapping: Vec<Rect> = Vec::new();
    let mut covered = vec![false; flat.items.len()];
    let mut rects: Vec<Option<Rect>> = Vec::with_capacity(flat.complex.len());
    let mut usable = Vec::with_capacity(flat.complex.len());
    for (region, from) in flat.complex.iter_mut().zip(&mut trace.complex) {
        let Some(rect) = on_page(region.path.bounding_box(), list.page) else {
            rects.push(None);
            usable.push(false);
            continue;
        };
        let widened = RegionTrace { step: from.step, piece: shown_in(&parts, rect, region.at, from.step, &mut left) };
        let ppi = dpi(&widened);
        if !(ppi.is_finite() && ppi > 0.0) {
            // No picture is made of it.
            rects.push(Some(rect));
            usable.push(false);
            continue;
        }
        let mut items = BTreeSet::new();
        for (i, bounds) in &shapes {
            let before = trace.list.get(*i).is_some_and(|t| t.step < from.step || (t.step == from.step && t.cut));
            if before && on_page(*bounds, rect).is_some() {
                items.insert(*i);
            }
        }
        *from = widened;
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
        usable.push(true);
    }

    // Another picture can show all of a region that has none of its own.
    let filled: Vec<(usize, Rect)> =
        trace.complex.iter().zip(&rects).zip(&usable).filter(|(_, u)| **u).filter_map(|((t, r), _)| Some((t.step, (*r)?))).collect();
    for ((from, rect), _) in trace.complex.iter().zip(&mut rects).zip(&usable).filter(|(_, u)| !**u) {
        if rect.is_some_and(|r| filled.iter().any(|(step, other)| *step >= from.step && inside(r, *other))) {
            *rect = Some(Rect::ZERO);
        }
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
    keep(&mut usable, &mut shown.iter().copied());
    flat.report.complex_regions = flat.complex.len();
    usable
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

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::CmsConversion;
    use crate::flatten::FillItem;
    use crate::ink::{Alternate, Ink, Spot};

    #[test]
    fn a_page_with_too_much_art_to_compare_lists_all_that_overprints() {
        let mut inks = InkSet::new();
        let spot = inks.add(Ink::Spot(Spot { name: "Gold".into(), alternate: Alternate::Cmyk([0.0, 0.2, 0.8, 0.1]), solidity: None })).unwrap();
        let fill = |rect: Rect, id, tint, overprint| {
            let paint = Paint::Solid(InkColor::Tints(vec![(id, tint)]));
            Item::Fill(FillItem {
                path: rect.to_path(0.1),
                rule: FillRule::NonZero,
                paint,
                overprint: Overprint { fill: overprint, stroke: overprint, nonzero: false },
            })
        };
        let art = Rect::new(10.0, 10.0, 50.0, 50.0);
        let veil = GroupItem {
            opacity: 0.5,
            children: vec![fill(art, InkId::process(Process::Cyan), 1.0, false)],
            ..crate::flatten::pdf::plain_group(None)
        };
        let items = vec![
            fill(art, spot, 1.0, false),
            Item::Group(veil),
            fill(Rect::new(20.0, 20.0, 30.0, 30.0), spot, 0.2, true),
            fill(Rect::new(70.0, 70.0, 80.0, 80.0), spot, 0.2, true),
        ];
        let list = DisplayList { page: Rect::new(0.0, 0.0, 100.0, 100.0), inks, items };
        let (notes, cms) = (PageNotes::default(), CmsConversion::fogra39());
        let settings = FlattenSettings { spot_overlaps: SpotOverlaps::ToProcess, ..FlattenSettings::default() };
        let mut cut = Cut { spots_apart: true, ..Cut::new(FlattenSweepLimits::default(), &notes) };
        let flat = flatten_cut(&list, &settings.cut, &mut cut).unwrap();
        let spots = Spots::new(&list.inks, &cms, 32, &settings);
        let listed = |tests| overprints(&list, &spots, &flat, &cut.trace, tests).len();
        assert_eq!((listed(MAX_BOX_TESTS), listed(0)), (1, 2));
    }

    /// The work of [`shown_in`] and the inks it finds for a row of `count` squares under one bar,
    /// for a picture as large as the bar, with work for `most`. `ink` gives each square's.
    fn work(count: u16, ink: &dyn Fn(u16) -> InkId, most: usize) -> (usize, usize) {
        let part = |rect: Rect, id| {
            let paint = Paint::Solid(InkColor::Tints(vec![(id, 1.0)]));
            let leaf = Leaf::paint(&paint, Overprint::default(), Around::default(), &InkSet::new());
            Part { at: 0, step: 0, shape: Shown::new(rect.to_path(0.1), FillRule::NonZero, Rect::new(0.0, 0.0, 1e6, 10.0), leaf), overlap: false }
        };
        let square = |i: u16| Rect::new(f64::from(i) * 10.0, 0.0, f64::from(i) * 10.0 + 8.0, 8.0);
        let all = Rect::new(0.0, 0.0, f64::from(count) * 10.0, 10.0);
        let mut parts: Vec<Part> = (0..count).map(|i| part(square(i), ink(i))).collect();
        parts.push(part(all, InkId::process(Process::Black)));
        // On top, a black square over each square. The search starts at the top, so the one that hides
        // the last square in line comes first, and the bar comes after all of them.
        parts.extend((0..count).map(|i| part(square(i), InkId::process(Process::Black))));
        let mut left = most;
        let piece = shown_in(&parts, all, 0, 0, &mut left);
        (most - left, piece.leaf.inks.len())
    }

    #[test]
    fn the_work_of_finding_hidden_art_is_bounded_and_even_for_art_of_one_ink() {
        let black = |_| InkId::process(Process::Black);
        let (few, many) = (work(1000, &black, MAX_HIDDEN_WORK).0, work(4000, &black, MAX_HIDDEN_WORK).0);
        assert!(many <= 5 * few, "{few} for 1000 squares, {many} for 4000");
        // Art of another ink is compared until the work is used up. It is hidden until then.
        let cyan = |_| InkId::process(Process::Cyan);
        assert_eq!(work(100, &cyan, MAX_HIDDEN_WORK).1, 1);
        assert_eq!(work(1000, &cyan, 100_000), (100_000, 2));
    }
}
