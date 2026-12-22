//! Trapping: where two colors meet that share little ink, the lighter one is spread a little into the
//! darker, so a press that prints one plate slightly out of place shows no paper between them.
//!
//! [`Trapper`] works on plates (see [`plates_in_bands`](crate::plates_in_bands)), not on a page's objects. It
//! takes a page's rows from the top down and gives them back with the traps in them. Its result depends
//! neither on how the rows are cut into bands nor on the number of threads.
//!
//! # What it does
//!
//! Tints are compared per ink, and a difference of [`TrapSettings::step`] or more makes an edge.
//!
//! - **Regions.** A pixel whose color lies between those on two opposite sides of it, as on an anti-aliased edge, or
//!   that is unlike all its neighbors, belongs to the nearest flat color at most two pixels away. Gradients
//!   that change by less than a step per pixel have no edges.
//! - **Which edges.** Two colors get a trap when each has a step more of some ink than the other, and the ink
//!   they share has less than half the neutral density of the lighter one.
//! - **Direction.** The color with the lower neutral density spreads into the other. When their densities are closer
//!   than [`TrapSettings::sliding`], the trap straddles the edge instead, half on each side; the odd pixel of an
//!   odd width goes into the darker color. Of two equal densities, the one whose own ink comes first in the
//!   trapping sequence counts as the lighter.
//! - **Black.** A color with a dense ink ([`TrapSettings::black_density`]) at [`TrapSettings::black_color`] or more is
//!   a black. It counts as the darker side, and its edges take [`TrapSettings::black_width`]. Next to a lighter color, the
//!   other inks in it stay `black_width` away from the edge, down to the tint the lighter color has of them, and
//!   they don't spread.
//! - **Thin regions.** A pixel takes the trap of its nearest boundary only, and the middle pixel between two
//!   boundaries takes none, so a trap covers at most half of a thin line. Lines one pixel thin get no trap.
//! - **Ink.** A trap adds the inks its color has more of, and takes none away.
//!
//! # Limits
//!
//! - Traps are whole pixels wide, and an edge is placed to within a pixel.
//! - [`JoinStyle`] shapes corners whose two sides run along the pixel grid for three pixels or more. Other corners
//!   are round.
//! - A trap follows the plates' pixels. It knows no paths and no fonts.

use std::sync::{Arc, Mutex};

use crate::coverage::filled;
use crate::density::{MAX_NEUTRAL_DENSITY, MIN_NEUTRAL_DENSITY};
use crate::plates::MAX_SPOT_INKS;

mod apply;
mod judge;
mod map;

use apply::{Piece, Reach, trap_piece};
use judge::{Rules, density_ramps, image_label};
use map::{MAP_BYTES, MARGIN, Owned, Rect, Rows};

/// The most plates a page is trapped on: the four process inks and [`MAX_SPOT_INKS`] spot inks.
pub const MAX_TRAP_INKS: usize = 4 + MAX_SPOT_INKS;

/// The widest trap in points. [`trap_width`] lowers wider ones to it.
pub const MAX_TRAP_POINTS: f64 = 4.0;

/// The widest trap in pixels, which bounds the rows held around a band. It is past [`MAX_TRAP_POINTS`] at 18 000 dpi.
pub const MAX_TRAP_PIXELS: u32 = 1024;

/// The most areas of one page.
pub const MAX_TRAP_AREAS: usize = 256;

/// The memory a [`TrapJob`] may take unless it says otherwise.
pub const DEFAULT_TRAP_MEMORY: u64 = 768 << 20;

/// How an ink takes part in trapping.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum TrapInkType {
    /// Traps by its density.
    #[default]
    Normal,
    /// A varnish or a similar ink. Never compared, spread or held back.
    Transparent,
    /// Hides the inks under it. It spreads into its neighbors, and nothing spreads into it.
    Opaque,
    /// Makes no edges, and is never spread or held back.
    OpaqueIgnore,
}

/// An ink of the job, in plate order.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TrapInk {
    /// The solid ink's neutral density, [`MIN_NEUTRAL_DENSITY`]`..=`[`MAX_NEUTRAL_DENSITY`]. See
    /// [`Process::neutral_density`](crate::Process::neutral_density).
    pub density: f32,
    /// How the ink takes part.
    pub ink_type: TrapInkType,
    /// The ink's place in the trapping sequence. Inks with the same place go in plate order.
    pub order: u16,
}

/// The shape of a trap at an outer corner.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum JoinStyle {
    /// A sharp corner.
    #[default]
    Miter,
    /// An arc around the corner.
    Round,
    /// A flat cut across the corner.
    Bevel,
}

/// The shape of a lighter color's trap where the color meets two abutting darker ones.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum EndStyle {
    /// The trap tapers to the point where the three meet.
    #[default]
    Miter,
    /// The trap wraps around that point, into both darker colors.
    Overlap,
}

/// Where the trap between an object and an image goes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ImagePlacement {
    /// Half on each side of the edge.
    #[default]
    Center,
    /// The object's ink goes into the image.
    Choke,
    /// The image's ink goes into the object.
    Spread,
    /// By density, as between objects. It can change sides along an edge where the image's colors vary.
    NeutralDensity,
}

/// How an area is trapped. Fractions run from 0 to 1.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct TrapSettings {
    /// The trap width in pixels, at most [`MAX_TRAP_PIXELS`]. 0 makes no traps. See [`trap_width`].
    pub width: u32,
    /// The trap width at a black, and how far a black's other inks stay from its edge, in pixels.
    pub black_width: u32,
    /// The shape of outer corners.
    pub join: JoinStyle,
    /// The shape of a trap's end where three colors meet.
    pub end: EndStyle,
    /// Where traps between objects and images go. One-bit images don't follow it.
    pub placement: ImagePlacement,
    /// Trap objects to images that aren't one-bit.
    pub objects_to_images: bool,
    /// Trap one image to another.
    pub images_to_images: bool,
    /// Trap the edges inside an image.
    pub images_internally: bool,
    /// Trap objects to one-bit images.
    pub one_bit_images: bool,
    /// The least tint difference that makes an edge.
    pub step: f32,
    /// The least tint of a dense ink that makes a black.
    pub black_color: f32,
    /// The least neutral density of an ink that makes a black, 0 to [`MAX_NEUTRAL_DENSITY`].
    pub black_density: f32,
    /// The ratio of the lighter to the darker density above which a trap straddles the edge. 0 centers every trap, and
    /// 1 none.
    pub sliding: f32,
    /// How much of the missing ink a trap adds. 0 adds none.
    pub reduction: f32,
}

impl Default for TrapSettings {
    fn default() -> Self {
        Self {
            width: 0,
            black_width: 0,
            join: JoinStyle::default(),
            end: EndStyle::default(),
            placement: ImagePlacement::default(),
            objects_to_images: true,
            images_to_images: true,
            images_internally: false,
            one_bit_images: true,
            step: 0.1,
            black_color: 1.0,
            black_density: 1.6,
            sliding: 0.7,
            reduction: 1.0,
        }
    }
}

impl TrapSettings {
    fn widest(&self) -> u32 {
        self.width.max(self.black_width)
    }

    fn check(&self) -> Result<(), TrapError> {
        let fractions = [
            ("step", self.step),
            ("black_color", self.black_color),
            ("sliding", self.sliding),
            ("reduction", self.reduction),
            ("black_density", self.black_density / MAX_NEUTRAL_DENSITY),
        ];
        if let Some((name, _)) = fractions.into_iter().find(|(_, value)| !(0.0..=1.0).contains(value)) {
            return Err(TrapError::Setting(name));
        }
        if self.widest() > MAX_TRAP_PIXELS {
            return Err(TrapError::Width(self.widest()));
        }
        Ok(())
    }
}

/// A width in pixels, from [`trap_width`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TrapWidth {
    /// The width in whole pixels. 0 when it is under one pixel.
    pub pixels: u32,
    /// Whether the width was lowered to [`MAX_TRAP_POINTS`].
    pub limited: bool,
    /// The lowest whole resolution at which the width is a pixel, when it is under one.
    pub needs_dpi: Option<u32>,
}

/// `points` as whole pixels at `dpi`, rounded half up. `None` for a negative or non-finite width, or a resolution
/// that isn't positive and finite.
pub fn trap_width(points: f64, dpi: f64) -> Option<TrapWidth> {
    if !points.is_finite() || points < 0.0 || !dpi.is_finite() || dpi <= 0.0 {
        return None;
    }
    // Room for a width that was typed as a decimal and kept as f32.
    const SLACK: f64 = 1e-6;
    let limited = points > MAX_TRAP_POINTS;
    let points = points.min(MAX_TRAP_POINTS);
    let exact = points * dpi / 72.0;
    if exact + SLACK < 1.0 {
        let needs_dpi = (points > 0.0).then(|| (72.0 / points - SLACK).ceil() as u32);
        return Some(TrapWidth { pixels: 0, limited, needs_dpi });
    }
    Some(TrapWidth { pixels: (exact + 0.5 + SLACK).floor() as u32, limited, needs_dpi: None })
}

/// A rectangle of the page in pixels, half open, and how it is trapped.
#[derive(Clone, Debug, PartialEq)]
pub struct TrapArea {
    /// The first column.
    pub x0: u32,
    /// The first row.
    pub y0: u32,
    /// The column after the last.
    pub x1: u32,
    /// The row after the last.
    pub y1: u32,
    /// How its pixels are trapped. `None` leaves them as they are.
    pub settings: Option<TrapSettings>,
}

/// A page to trap.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct TrapJob {
    /// The page's width in pixels.
    pub width: u32,
    /// The page's height in pixels.
    pub height: u32,
    /// The plates' inks, in plate order.
    pub inks: Vec<TrapInk>,
    /// The areas to trap. Where they overlap, the last one counts; pixels in none stay as they are. An area's
    /// traps take account of what lies just outside it.
    pub areas: Vec<TrapArea>,
    /// The labels (see [`Trapper::push`]) of one-bit images.
    pub one_bit_labels: Vec<u16>,
    /// The most bytes to hold at a time, the rows given back included.
    pub memory: u64,
    /// The most threads to use. Fewer are used when memory or the rows at hand don't allow for more, or
    /// where threads can't be started.
    pub threads: usize,
}

impl TrapJob {
    /// A page without areas: nothing is trapped until [`areas`](Self::areas) are added.
    pub fn new(width: u32, height: u32, inks: Vec<TrapInk>) -> Self {
        Self { width, height, inks, areas: Vec::new(), one_bit_labels: Vec::new(), memory: DEFAULT_TRAP_MEMORY, threads: 1 }
    }
}

/// Why a page can't be trapped.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
#[non_exhaustive]
pub enum TrapError {
    /// The page has no pixels.
    #[error("the page has no pixels")]
    EmptyPage,
    /// There are no inks, or more than [`MAX_TRAP_INKS`].
    #[error("can't trap {0} inks: it takes 1 to {most}", most = MAX_TRAP_INKS)]
    Inks(usize),
    /// The density of the ink at this place isn't a neutral density.
    #[error("ink {0} has no usable neutral density")]
    Density(usize),
    /// This setting is out of its range.
    #[error("the trap setting {0} is out of range")]
    Setting(&'static str),
    /// A width is over [`MAX_TRAP_PIXELS`].
    #[error("a trap of {0} pixels is too wide: the limit is {most}", most = MAX_TRAP_PIXELS)]
    Width(u32),
    /// There are more than [`MAX_TRAP_AREAS`] areas.
    #[error("{0} trap areas are too many: the limit is {most}", most = MAX_TRAP_AREAS)]
    Areas(usize),
    /// The planes given aren't one per ink, or not whole rows of the same number, or the labels don't match them.
    #[error("the planes don't hold the same whole rows for every ink")]
    Rows,
    /// More rows came than the page has.
    #[error("more rows than the page has")]
    TooManyRows,
    /// The page's last rows are missing.
    #[error("{0} rows of the page are missing")]
    MissingRows(u32),
    /// The rows at hand need more memory than the job allows. Smaller bands need less (see [`Trapper::plan`]).
    #[error("trapping these rows needs {needed} bytes, over the limit of {limit}")]
    Memory {
        /// The bytes needed.
        needed: u64,
        /// The job's limit.
        limit: u64,
    },
    /// The memory could not be allocated.
    #[error("not enough memory to trap")]
    OutOfMemory,
}

/// Rows with their traps.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TrappedRows {
    /// The first row on the page, from the top.
    pub top: u32,
    /// How many rows. Can be 0.
    pub rows: u32,
    /// A plane per ink, `rows` times the page's width.
    pub planes: Vec<Vec<u8>>,
}

/// What an area's traps came to. Every pixel counts for the area that decides it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct TrapStats {
    /// Pairs of neighboring pixels with an edge between them, trapped or not.
    pub edges: u64,
    /// Pixels under a trap.
    pub traps: u64,
    /// Pixels that got no trap because their region is one pixel thin.
    pub thin_skipped: u64,
    /// Pairs of neighboring pixels whose edge isn't trapped because the settings leave out that kind of
    /// image edge.
    pub image_edges_skipped: u64,
}

impl TrapStats {
    fn add(&mut self, other: Self) {
        self.edges += other.edges;
        self.traps += other.traps;
        self.thin_skipped += other.thin_skipped;
        self.image_edges_skipped += other.image_edges_skipped;
    }
}

/// How to cut a page into bands, from [`Trapper::plan`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct TrapPlan {
    /// Rows to give [`Trapper::push`] at a time.
    pub rows: u32,
    /// How many bands of that height the page has.
    pub bands: u32,
    /// The rows held on each side of a band.
    pub halo: u32,
    /// The memory the trapper and the caller's band before and after it take, in bytes.
    pub memory: u64,
}

/// An area with something to trap.
struct ActiveArea {
    /// Its place in the job.
    index: usize,
    rect: Rect,
    /// The areas after it that cover some of it.
    later: Vec<Rect>,
    rules: Rules,
    reach: Reach,
}

/// Traps a page's plates, given its rows from the top down.
///
/// ```
/// use craft_prepress::Process;
/// use craft_prepress::trap::{TrapArea, TrapInk, TrapInkType, TrapJob, TrapSettings, Trapper};
///
/// // Six pixels of yellow beside six of cyan.
/// let (width, height) = (12, 1);
/// let yellow: Vec<u8> = (0..12).map(|x| if x < 6 { 255 } else { 0 }).collect();
/// let cyan: Vec<u8> = yellow.iter().map(|tint| 255 - tint).collect();
///
/// let ink = |p: Process| TrapInk { density: p.neutral_density(), ink_type: TrapInkType::Normal, order: p.index() as u16 };
/// let mut settings = TrapSettings::default();
/// settings.width = 2;
/// let mut job = TrapJob::new(width, height, vec![ink(Process::Cyan), ink(Process::Yellow)]);
/// job.areas.push(TrapArea { x0: 0, y0: 0, x1: width, y1: height, settings: Some(settings) });
///
/// let mut trapper = Trapper::new(job)?;
/// let trapped = trapper.push(&[&cyan, &yellow], None)?;
/// let stats = trapper.finish()?;
/// // Yellow is the lighter ink: it runs two pixels on, under the cyan, which stays as it was.
/// assert_eq!(trapped.planes[1], [255, 255, 255, 255, 255, 255, 255, 255, 0, 0, 0, 0]);
/// assert_eq!(trapped.planes[0], cyan);
/// assert_eq!(stats[0].traps, 2);
/// # Ok::<(), craft_prepress::trap::TrapError>(())
/// ```
pub struct Trapper {
    width: usize,
    height: usize,
    memory: u64,
    threads: usize,
    active: Vec<ActiveArea>,
    halo: usize,
    /// The rows still needed, from page row `top`.
    planes: Vec<Vec<u8>>,
    labels: Vec<u16>,
    top: usize,
    /// Rows received.
    received: usize,
    /// Rows given back.
    done: usize,
    stats: Vec<TrapStats>,
}

impl Trapper {
    /// Checks the job. Nothing is allocated for the page yet.
    pub fn new(job: TrapJob) -> Result<Self, TrapError> {
        let TrapJob { width, height, inks, areas, mut one_bit_labels, memory, threads } = job;
        if width == 0 || height == 0 {
            return Err(TrapError::EmptyPage);
        }
        if inks.is_empty() || inks.len() > MAX_TRAP_INKS {
            return Err(TrapError::Inks(inks.len()));
        }
        if let Some(i) = inks.iter().position(|ink| !(MIN_NEUTRAL_DENSITY..=MAX_NEUTRAL_DENSITY).contains(&ink.density)) {
            return Err(TrapError::Density(i));
        }
        if areas.len() > MAX_TRAP_AREAS {
            return Err(TrapError::Areas(areas.len()));
        }
        areas.iter().filter_map(|area| area.settings.as_ref()).try_for_each(TrapSettings::check)?;

        one_bit_labels.retain(|label| image_label(*label) != 0);
        one_bit_labels.sort_unstable();
        one_bit_labels.dedup();
        let one_bit_labels: Arc<[u16]> = one_bit_labels.into();
        let (width, height) = (width as usize, height as usize);
        let page = Rect { x0: 0, y0: 0, x1: width, y1: height };
        let on_page = |a: &TrapArea| Rect { x0: a.x0 as usize, y0: a.y0 as usize, x1: a.x1 as usize, y1: a.y1 as usize }.intersect(&page);
        let rects: Vec<Rect> = areas.iter().map(on_page).collect();
        let density = density_ramps(&inks);
        let active: Vec<ActiveArea> = areas
            .iter()
            .enumerate()
            .filter_map(|(index, area)| {
                let settings = area.settings.as_ref().filter(|s| s.widest() > 0)?;
                let rect = rects[index];
                let later: Vec<Rect> = rects[index + 1..].iter().map(|r| r.intersect(&rect)).filter(|r| !r.is_empty()).collect();
                let hidden = rect.is_empty() || later.contains(&rect);
                (!hidden).then(|| ActiveArea {
                    index,
                    rect,
                    later,
                    rules: Rules::new(settings, &inks, &density, &one_bit_labels),
                    reach: Reach::new(settings.widest(), settings.join),
                })
            })
            .collect();
        let halo = active.iter().map(|area| area.reach.rows + MARGIN).max().unwrap_or(0) as usize;
        Ok(Self {
            width,
            height,
            memory,
            threads: threads.max(1),
            active,
            halo,
            planes: vec![Vec::new(); inks.len()],
            labels: Vec::new(),
            top: 0,
            received: 0,
            done: 0,
            stats: vec![TrapStats::default(); areas.len()],
        })
    }

    /// The rows above and below a row that decide its traps: [`push`](Self::push) gives rows back this many rows late.
    /// 0 when nothing is trapped.
    pub fn halo(&self) -> u32 {
        self.halo as u32
    }

    /// The bands to cut the page into: as high as a third of the job's memory allows, the other two thirds being for
    /// the bands the caller holds before and after, and at most `max_rows`. An error when the memory allows
    /// for less than four times the [`halo`](Self::halo) and less than `max_rows` and the page.
    pub fn plan(&self, max_rows: u32) -> Result<TrapPlan, TrapError> {
        let most = (max_rows.max(1) as usize).min(self.height);
        let row = self.width as u64 * (self.planes.len() as u64 + LABEL_BYTES + MAP_BYTES);
        let bytes = |rows: usize| (rows as u64 + 2 * self.halo as u64).saturating_mul(row).saturating_mul(3);
        let fits = (self.memory / 3 / row).saturating_sub(2 * self.halo as u64);
        let rows = most.min(usize::try_from(fits).unwrap_or(usize::MAX));
        let least = most.min((4 * self.halo).max(1));
        if rows < least {
            return Err(TrapError::Memory { needed: bytes(least), limit: self.memory });
        }
        Ok(TrapPlan { rows: rows as u32, bands: self.height.div_ceil(rows) as u32, halo: self.halo as u32, memory: bytes(rows) })
    }

    /// Takes the page's next rows: a plane per ink, each any number of whole rows, and the rows that are finished
    /// with them come back.
    ///
    /// `labels` says which pixels show an image: 0 for artwork, else a number per image. 65535 stands for
    /// images past the last number, and is trapped as artwork. `None` is all artwork.
    ///
    /// The rows are trapped in one go with up to twice the [`halo`](Self::halo) of rows around them, so many small bands take
    /// longer than a few large ones. After an error the trapper is as it was before the call, unless
    /// it is [`TrapError::OutOfMemory`].
    pub fn push(&mut self, planes: &[&[u8]], labels: Option<&[u16]>) -> Result<TrappedRows, TrapError> {
        let len = planes.first().map_or(0, |plane| plane.len());
        let whole = planes.len() == self.planes.len() && len.is_multiple_of(self.width) && planes.iter().all(|plane| plane.len() == len);
        if !whole || labels.is_some_and(|labels| labels.len() != len) {
            return Err(TrapError::Rows);
        }
        let received = self.received + len / self.width;
        if received > self.height {
            return Err(TrapError::TooManyRows);
        }
        let ready = if received == self.height { received } else { received.saturating_sub(self.halo).max(self.done) };
        let threads = self.threads_within(received, ready)?;

        for (held, plane) in self.planes.iter_mut().zip(planes) {
            held.try_reserve_exact(len).map_err(|_| TrapError::OutOfMemory)?;
            held.extend_from_slice(plane);
        }
        self.hold_labels(labels, len)?;
        self.received = received;
        self.trap_to(ready, threads)
    }

    /// Ends the page: the counts of each of the job's areas. All rows have come back by then, the last ones from
    /// the [`push`](Self::push) that completed the page.
    pub fn finish(self) -> Result<Vec<TrapStats>, TrapError> {
        match self.height - self.received {
            0 => Ok(self.stats),
            missing => Err(TrapError::MissingRows(missing as u32)),
        }
    }

    /// Labels are held only once a band has some, for all rows held.
    fn hold_labels(&mut self, labels: Option<&[u16]>, len: usize) -> Result<(), TrapError> {
        if labels.is_none() && self.labels.is_empty() {
            return Ok(());
        }
        let held = self.planes.first().map_or(0, Vec::len);
        self.labels.try_reserve_exact(held - self.labels.len()).map_err(|_| TrapError::OutOfMemory)?;
        self.labels.resize(held - len, 0);
        match labels {
            Some(labels) => self.labels.extend_from_slice(labels),
            None => self.labels.resize(held, 0),
        }
        Ok(())
    }

    /// How many threads can trap the rows from `done` to `ready` within the job's memory, with rows up to `received` held.
    fn threads_within(&self, received: usize, ready: usize) -> Result<usize, TrapError> {
        let inks = self.planes.len() as u64;
        let rows = (ready - self.done) as u64;
        let fixed = (received - self.top) as u64 * (inks + LABEL_BYTES) + rows * inks;
        let needed = |threads: usize| {
            (fixed + rows * MAP_BYTES + (2 * self.halo as u64 * MAP_BYTES + ROW_BYTES) * threads as u64).saturating_mul(self.width as u64)
        };
        // A thread's rows are at least as many as the ones around them that it looks at too.
        let most = self.threads.min((ready - self.done) / (2 * self.halo).max(1)).max(1);
        (1..=most).rev().find(|threads| needed(*threads) <= self.memory).ok_or(TrapError::Memory { needed: needed(1), limit: self.memory })
    }

    /// Traps the rows up to `ready` and lets go of the rows that later ones don't need.
    fn trap_to(&mut self, ready: usize, threads: usize) -> Result<TrappedRows, TrapError> {
        let (from, width) = (self.done, self.width);
        let held = (from - self.top) * width..(ready - self.top) * width;
        let mut planes = Vec::with_capacity(self.planes.len());
        for plane in &self.planes {
            let mut out = filled(held.len(), 0).ok_or(TrapError::OutOfMemory)?;
            out.copy_from_slice(&plane[held.clone()]);
            planes.push(out);
        }
        if ready > from && !self.active.is_empty() {
            self.trap(from..ready, threads, &mut planes)?;
        }
        self.done = ready;
        let keep = ready.saturating_sub(self.halo).max(self.top);
        let gone = (keep - self.top) * width;
        for plane in &mut self.planes {
            plane.drain(..gone);
        }
        self.labels.drain(..gone.min(self.labels.len()));
        self.top = keep;
        Ok(TrappedRows { top: from as u32, rows: (ready - from) as u32, planes })
    }

    /// Traps `rows` in `planes`, which hold them untrapped, in as many chunks as threads.
    fn trap(&mut self, rows: std::ops::Range<usize>, threads: usize, planes: &mut [Vec<u8>]) -> Result<(), TrapError> {
        let height = rows.len().div_ceil(threads);
        let mut chunks: Vec<(usize, Vec<&mut [u8]>)> = rows.step_by(height).map(|top| (top, Vec::with_capacity(planes.len()))).collect();
        for plane in planes {
            for ((_, out), part) in chunks.iter_mut().zip(plane.chunks_mut(height * self.width)) {
                out.push(part);
            }
        }
        let helpers = chunks.len() - 1;
        let queue = Mutex::new(chunks);
        let results = Mutex::new(Vec::new());
        let work = || {
            loop {
                let next = queue.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).pop();
                let Some((top, mut out)) = next else { return };
                let result = self.trap_chunk(top, &mut out);
                results.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).push(result);
            }
        };
        std::thread::scope(|scope| {
            for _ in 0..helpers {
                // This thread takes the chunks a thread that can't start would have.
                let _ = std::thread::Builder::new().spawn_scoped(scope, work);
            }
            work();
        });
        for result in results.into_inner().unwrap_or_else(|poisoned| poisoned.into_inner()) {
            for (index, stats) in result.ok_or(TrapError::OutOfMemory)? {
                self.stats[index].add(stats);
            }
        }
        Ok(())
    }

    /// Traps the chunk of rows from page row `top` that `out` holds. The counts by area, `None` when memory runs out.
    fn trap_chunk(&self, top: usize, out: &mut [&mut [u8]]) -> Option<Vec<(usize, TrapStats)>> {
        let rows = Rows {
            planes: self.planes.iter().map(Vec::as_slice).collect(),
            labels: Some(self.labels.as_slice()).filter(|labels| !labels.is_empty()),
            width: self.width,
            top: self.top,
        };
        let height = out.first().map_or(0, |plane| plane.len() / self.width);
        let chunk = Rect { x0: 0, y0: top, x1: self.width, y1: top + height };
        let held = Rect { x0: 0, y0: self.top, x1: self.width, y1: self.received };
        let mut counts = Vec::new();
        for area in &self.active {
            let rect = area.rect.intersect(&chunk);
            if rect.is_empty() {
                continue;
            }
            let later = area.later.iter().map(|r| r.intersect(&rect)).filter(|r| !r.is_empty()).collect();
            let around = rect.grown((area.reach.rows + MARGIN) as usize).intersect(&held);
            let piece = Piece { rows: &rows, around, owned: &Owned { rect, later }, reach: area.reach };
            counts.push((area.index, trap_piece(&piece, &area.rules, out, top)?));
        }
        Some(counts)
    }
}

/// The bytes a pixel's label takes.
const LABEL_BYTES: u64 = 2;

/// The bytes per column that each thread works with, whatever the number of rows.
const ROW_BYTES: u64 = 64;
