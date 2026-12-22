//! A PDF page separated into plates, one gray film per ink.
//!
//! A plate is the page rendered with hayro-interpret's plate mode
//! (`InterpreterSettings::plate`): every paint draws its tint of one ink as gray, and a paint
//! that overprints without naming the ink leaves the film as it is (ISO 32000-2 §8.6.7).
//! Clipping, anti-aliasing, soft masks, transparency groups and blending stay the renderer's
//! own. `Separation` and `DeviceN` colorants paint their own plates, DeviceCMYK its four
//! components, DeviceGray black only, and other process color converts to CMYK through the
//! printing condition (see [`Conversion`]).
//!
//! Ported from storytold/pdfcraft#2770 by Guillem Hermida (`crates/render/src/separations.rs` at
//! 6fcf2a4, MIT OR Apache-2.0), with craft-cms in place of moxcms.

use std::collections::HashSet;
use std::ops::ControlFlow;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, Mutex};

use craft_cms::Profile;
use craft_pdf::interpret::InterpreterSettings;
use craft_pdf::interpret::color::{CmykSimulation, Ink as PdfInk, InkSinkFn, Plate};
use craft_pdf::raster::{self, MAX_SIDE, RenderCache};
use craft_pdf::syntax::Pdf;
use craft_pdf::syntax::object::dict::keys::{DEST_OUTPUT_PROFILE, OUTPUT_CONDITION, OUTPUT_CONDITION_IDENTIFIER, OUTPUT_INTENTS, S};
use craft_pdf::syntax::object::{Array, Dict, Name, Rect, Stream, String as PdfText};
use craft_pdf::syntax::page::Rotation;
use craft_pdf::{OpenError, open_slice};

use crate::cms::{CmsConversion, ProfileError, srgb8_to_lab};
use crate::ink::{Alternate, InkId, InkSet, Spot};

/// Spot inks separated per page, after the four process inks. More than any press runs: a
/// `DeviceN` space has at most 32 colorants, and every plate costs a render and a byte per
/// pixel. Further spot inks are listed in [`Plates::unseparated`].
pub const MAX_SPOT_INKS: usize = 32;

/// Device pixels per plate (4 MP, 2000 × 2000), so a page with many inks stays within a few
/// hundred megabytes. The resolution is reduced to fit; [`Plates::dpi`] says what was used.
pub const MAX_PLATE_PIXELS: f32 = 4.0e6;

/// Pixels per plate of a page separated in bands (256 MP, 16000 × 16000). It bounds the memory a
/// page's bands add up to; a long page reaches it, while across a Letter or A4 page the side limit
/// stops near 960 dpi first. The resolution is reduced to fit. It does not bound the band count: a
/// page a few points wide and very tall still makes one band per 8192 rows.
pub const MAX_BANDED_PIXELS: f32 = 2.56e8;

/// The resolution, in pixels per point, inks are discovered at before the plates render.
const DISCOVERY_SCALE: f32 = 0.1;

/// Spot ink names recorded while discovering, past which further names are dropped.
const MAX_LISTED_SPOTS: usize = MAX_SPOT_INKS * 4;

/// Output intents looked at per page: each can cost a profile's decoding and parsing.
const MAX_OUTPUT_INTENTS: usize = 16;

/// Decoding limit for an output intent's profile.
const MAX_PROFILE_BYTES: usize = 16 << 20;

/// The most one rounding to `f32` changes a value, as a part of the value.
const ROUNDING: f32 = 0.5 * f32::EPSILON;

/// The longest output condition kept, in characters.
const MAX_CONDITION: usize = 160;

/// The printing condition process color converts to when the page has no usable output
/// intent.
#[derive(Clone, Debug, Default)]
#[non_exhaustive]
pub enum Fallback {
    /// craft-cms's Coated FOGRA39 profile.
    #[default]
    Fogra39,
    /// The caller's CMYK ICC profile.
    Profile(Arc<[u8]>),
    /// The ISO 32000-2 §10.4.2.4 device formulas, black generation and undercolor removal the
    /// identity: neutral RGB goes to black alone, ICCBased CMYK separates as it is.
    DeviceFormulas,
}

/// How [`plates`] separates.
#[derive(Clone, Debug)]
pub struct Options {
    /// Honor `OP`, `op` and `OPM` as a separating device does. Without it every paint knocks
    /// out what is under it.
    pub overprint: bool,
    /// The printing condition when the page has no output intent with a usable CMYK profile.
    pub fallback: Fallback,
}

impl Default for Options {
    fn default() -> Self {
        Self { overprint: true, fallback: Fallback::default() }
    }
}

/// How process color that isn't CMYK already became CMYK.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum Conversion {
    /// Through the CMYK profile of the page's or document's output intent (ISO 32000-2
    /// §14.11.5).
    OutputIntent {
        /// The profile's description, else the intent's output condition.
        profile: String,
        /// The intent's `/OutputConditionIdentifier`, such as `FOGRA39`.
        condition: Option<String>,
    },
    /// Through [`Fallback::Fogra39`] or [`Fallback::Profile`]; the profile's description.
    Fallback {
        /// The profile's description.
        profile: String,
    },
    /// By [`Fallback::DeviceFormulas`].
    DeviceFormulas,
}

/// A page separated into plates.
#[derive(Clone, Debug)]
pub struct Plates {
    /// The process inks, then the spot inks the page paints, in the order first painted. Spots
    /// carry a Lab alternate measured from their sRGB appearance at 100%.
    pub inks: InkSet,
    /// Spot inks past [`MAX_SPOT_INKS`]: listed, not separated.
    pub unseparated: Vec<String>,
    /// Plate width in pixels.
    pub width: u32,
    /// Plate height in pixels.
    pub height: u32,
    /// The resolution the plates rendered at, after [`MAX_PLATE_PIXELS`].
    pub dpi: f32,
    /// How the page's CMYK was converted to the plates' inks.
    pub conversion: Conversion,
    /// One plane per ink, in [`InkSet::iter`] order: the tint per pixel, row-major, 0 for no
    /// ink and 255 for 100%.
    pub planes: Vec<Vec<u8>>,
}

impl Plates {
    /// Ink `id`'s plane.
    pub fn plane(&self, id: InkId) -> Option<&[u8]> {
        self.planes.get(id.index()).map(Vec::as_slice)
    }

    /// Ink `id`'s tint at pixel (`x`, `y`), 0–255.
    pub fn tint(&self, id: InkId, x: u32, y: u32) -> Option<u8> {
        self.plane(id)?.get(self.index_of(x, y)?).copied()
    }
}

/// Why a page could not be separated.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// The PDF could not be opened.
    #[error(transparent)]
    Open(#[from] OpenError),
    /// The requested page is not in the document.
    #[error("page {0} does not exist")]
    NoPage(usize),
    /// The resolution is zero, negative, infinite or NaN.
    #[error("the resolution must be positive and finite")]
    InvalidDpi,
    /// The fallback profile is not usable as a printing condition.
    #[error("the fallback profile can't be a printing condition: {0}")]
    Profile(#[from] ProfileError),
    /// After a [`raster::Error::BackendPanic`] the document is dropped; nothing else is kept.
    #[error(transparent)]
    Render(#[from] raster::Error),
}

/// Separates page `page` (from 0) of `pdf` at `dpi`, reduced to fit [`MAX_PLATE_PIXELS`] and
/// the renderer's side limit: one plate per ink, the four process inks and up to
/// [`MAX_SPOT_INKS`] spot inks the page paints. Spot inks only soft masks use are left out
/// (masks don't print). [`plates_in_bands`] separates at higher resolutions. Never panics.
pub fn plates(pdf: &[u8], page: usize, dpi: f32, opts: &Options) -> Result<Plates, Error> {
    let mut whole = None;
    // One band of the whole page: `plate_scale` keeps it within `MAX_PLATE_PIXELS`.
    separate(pdf, page, dpi, opts, plate_scale, BandLimit { pixels: MAX_PLATE_PIXELS, rows: Some(u32::MAX) }, &mut |band: Band| {
        whole = Some(band.plates);
        ControlFlow::Break(())
    })?;
    whole.ok_or(Error::Render(raster::Error::OutputLimit))
}

/// Rows of a page's plates, from [`plates_in_bands`].
#[derive(Clone, Debug)]
pub struct Band {
    /// The band's first row on the page, from the top.
    pub top: u32,
    /// The page's height in pixels. The band's own height is the plates' height.
    pub page_height: u32,
    /// The band's plates: as wide as the page, `height` rows from `top`. Every band has the
    /// same inks, in the same order.
    pub plates: Plates,
}

/// Separates page `page` (from 0) of `pdf` at `dpi` as [`plates`] does, in bands from the top
/// down, each at most [`MAX_PLATE_PIXELS`]. The resolution is reduced only to fit the
/// renderer's side limit across the page (`MAX_SIDE`, 8192 pixels) and [`MAX_BANDED_PIXELS`]
/// in all; [`Plates::dpi`] says what was used. The page's inks are found once, so every band has the same ones.
///
/// `each` gets the bands in order and returns [`ControlFlow::Break`] to stop. Each band renders
/// the page again, clipped to its rows. Never panics.
pub fn plates_in_bands(pdf: &[u8], page: usize, dpi: f32, opts: &Options, mut each: impl FnMut(Band) -> ControlFlow<()>) -> Result<(), Error> {
    separate(pdf, page, dpi, opts, banded_scale, BandLimit { pixels: MAX_PLATE_PIXELS, rows: None }, &mut each)
}

/// The printing condition page `page` (from 0) of `pdf` separates through with `opts`: the CMYK
/// profile of its output intent, else of [`Options::fallback`]. Build an
/// [`Output`](crate::Output) from it, so a composite converts the plates from the profile they
/// were made for. `None` for [`Fallback::DeviceFormulas`] when the page has no usable output
/// intent: those plates are device values of no profile. Never panics.
pub fn press_profile(pdf: &[u8], page: usize, opts: &Options) -> Result<Option<Profile>, Error> {
    let doc = open_slice(pdf, None)?;
    if doc.pages().get(page).is_none() {
        return Err(Error::NoPage(page));
    }
    if let Ok(Some((_, conversion, _))) = catch_unwind(AssertUnwindSafe(|| intent_condition(&doc, page))) {
        return Ok(Some(conversion.profile().clone()));
    }
    Ok(match &opts.fallback {
        Fallback::DeviceFormulas => None,
        Fallback::Fogra39 => Some(CmsConversion::fogra39().profile().clone()),
        Fallback::Profile(icc) => Some(CmsConversion::new(icc)?.profile().clone()),
    })
}

struct BandLimit {
    pixels: f32,
    rows: Option<u32>,
}

impl BandLimit {
    /// The most pixels the whole page may have. With `rows` given the bands are parts of one
    /// plate, which `pixels` bounds; else `pixels` bounds a band only.
    fn page_limit(&self) -> f32 {
        if self.rows.is_some() { self.pixels } else { MAX_BANDED_PIXELS }
    }
}

/// Separates at `scale_of`'s scale, in the requested rows or as many as fit the plate limit.
fn separate(
    pdf: &[u8],
    page: usize,
    dpi: f32,
    opts: &Options,
    scale_of: impl Fn(f32, f32, f32) -> f32,
    limit: BandLimit,
    each: &mut dyn FnMut(Band) -> ControlFlow<()>,
) -> Result<(), Error> {
    if !dpi.is_finite() || dpi <= 0.0 {
        return Err(Error::InvalidDpi);
    }
    let doc = open_slice(pdf, None)?;
    let (simulation, conversion) = match catch_unwind(AssertUnwindSafe(|| output_intent(&doc, page))) {
        Ok(Some(found)) => (Some(found.0), found.1),
        Ok(None) | Err(_) => fallback(&opts.fallback)?,
    };
    let pages = doc.pages();
    let p = pages.get(page).ok_or(Error::NoPage(page))?;
    let (w, h) = p.render_dimensions();
    if !w.is_finite() || !h.is_finite() || w <= 0.0 || h <= 0.0 {
        return Err(Error::Render(raster::Error::InvalidPage));
    }
    let scale = scale_of(w, h, dpi / 72.0);
    let cache = RenderCache::new();
    // Inks are found on a small render of the whole page, within the renderer's limits.
    let (inks, separated, unseparated) = discover(p, &cache, plate_scale_within(w, h, DISCOVERY_SCALE.min(scale), limit.pixels))?;
    // Only each band's viewport goes to the renderer, so the page itself may pass the renderer's
    // own size limits.
    let turned = matches!(p.rotation(), Rotation::Horizontal | Rotation::FlippedHorizontal);
    let sides = page_sides((w, h), &p.intersected_crop_box(), p.user_unit(), turned);
    let [width, page_height] = page_pixels(sides, scale, limit.page_limit());
    // A band is within the plate cap and, like any render, the renderer's side limit.
    let fit = (limit.pixels / width as f32).floor().clamp(1.0, MAX_SIDE as f32) as u32;
    if u64::from(width) * u64::from(page_height) > MAX_BANDED_PIXELS as u64 {
        return Err(Error::Render(raster::Error::OutputLimit));
    }
    let rows = limit.rows.unwrap_or(fit).clamp(1, page_height);
    let mut top = 0;
    while top < page_height {
        let height = rows.min(page_height - top);
        let mut planes = Vec::with_capacity(separated.len());
        for ink in &separated {
            let plate = Plate { ink: ink.clone(), overprint: opts.overprint, simulation: simulation.clone(), spots_as_process: false };
            let settings = InterpreterSettings { plate: Some(plate), ..Default::default() };
            let viewport = raster::Options { size: Some([width, height]), offset: [0.0, top as f32], ..film(scale) };
            let film = raster::render(p, &cache, &settings, &viewport)?;
            // The film is gray on white: its red channel is the paper left uncovered.
            planes.push(film.bytes().as_chunks::<4>().0.iter().map(|[red, ..]| 255 - red).collect());
        }
        let plates =
            Plates { inks: inks.clone(), unseparated: unseparated.clone(), width, height, dpi: scale * 72.0, conversion: conversion.clone(), planes };
        if each(Band { top, page_height, plates }).is_break() {
            break;
        }
        top += height;
    }
    Ok(())
}

/// The inks page `p` paints, found at `scale`, a low resolution: the process inks, then up to
/// [`MAX_SPOT_INKS`] spots as the [`InkSet`], the renderer's inks to separate in the same
/// order, and the names of spots left unseparated.
fn discover<'a>(p: &'a craft_pdf::syntax::page::Page<'a>, cache: &RenderCache<'a>, scale: f32) -> Result<(InkSet, Vec<PdfInk>, Vec<String>), Error> {
    let log = Arc::new(Mutex::new(SpotLog::default()));
    let settings = InterpreterSettings { ink_sink: Some(spot_sink(&log)), ..Default::default() };
    raster::render(p, cache, &settings, &film(scale))?;
    let spots = std::mem::take(&mut log.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).order);

    let mut inks = InkSet::new();
    let mut separated: Vec<PdfInk> = PdfInk::PROCESS.to_vec();
    let mut unseparated = Vec::new();
    for (ink, swatch) in spots {
        if separated.len() >= 4 + MAX_SPOT_INKS {
            unseparated.push(ink.name().to_string());
            continue;
        }
        let alternate = Alternate::Lab(srgb8_to_lab(swatch).unwrap_or([0.0; 3]));
        let spot = Spot { name: ink.name().to_string(), alternate, solidity: None };
        // hayro hands over names with their `#xx` escapes decoded, so `#` here is a literal
        // character. Two names that read the same after lossy UTF-8 decoding share one plate.
        match inks.add_decoded(spot) {
            Some(id) if id.index() == separated.len() => separated.push(ink),
            _ => unseparated.push(ink.name().to_string()),
        }
    }
    Ok((inks, separated, unseparated))
}

/// Raster options for a gray film at `scale`. The plate's film must keep its tints: no color
/// replacement.
fn film(scale: f32) -> raster::Options {
    raster::Options { scale: [scale, scale], background: [255; 4], color_replacement: None, ..Default::default() }
}

/// A side of a page as the PDF reader gives it, in points.
#[derive(Clone, Copy)]
struct Side {
    length: f32,
    /// How far `length` can be from the side the file says, through `f32` rounding.
    error: f32,
}

/// The sides of a page of `size` (width, height), from the box it comes from, its `/UserUnit` and
/// whether it is turned by 90 or 270 degrees.
///
/// The reader rounds each corner of the box, so a side can be off by a part of the distance of
/// both its corners from the origin, however short it is. It then rounds the difference, and with
/// a `/UserUnit` other than 1 that unit and the product.
fn page_sides(size: (f32, f32), page_box: &Rect, user_unit: f32, turned: bool) -> [Side; 2] {
    let x = page_box.x0.abs() + page_box.x1.abs();
    let y = page_box.y0.abs() + page_box.y1.abs();
    let [across, down] = if turned { [y, x] } else { [x, y] };
    let roundings = if user_unit == 1.0 { 1.0 } else { 3.0 };
    [(size.0, across), (size.1, down)].map(|(length, corners)| Side { length, error: ROUNDING * (corners as f32 * user_unit + roundings * length) })
}

/// The size in pixels of a page at `scale`: a side within rounding error of a whole number of
/// pixels is that number, any other is rounded down, and no side is under one pixel. The error is
/// the reader's ([`page_sides`]) and three roundings more: the caller's resolution, the scale
/// (that by 72) and length × scale.
///
/// A side that is really a little short of a whole number is taken for whole once the error is as
/// large as what is missing. At 300 dpi and without a `/UserUnit` the error is at most 0.003 pixels
/// for a box within 1000 pt of the origin and 0.04 within 14,400 pt. From half a pixel on, `f32` can't tell the fraction,
/// and the side is rounded to the nearest number: a side of about 1.7 million pixels, or a short
/// one about 4 million pixels from the origin.
///
/// The scale functions keep the page's exact area within `max_pixels`. Whole numbers past that
/// were not the page's true size, so both sides are then rounded down.
fn page_pixels(sides: [Side; 2], scale: f32, max_pixels: f32) -> [u32; 2] {
    let cut = |side: Side| (side.length * scale).floor();
    let whole = sides.map(|side| {
        let pixels = side.length * scale;
        let nearest = pixels.round();
        let error = side.error * scale + 3.0 * ROUNDING * pixels;
        if (pixels - nearest).abs() <= error { nearest } else { cut(side) }
    });
    let fits = f64::from(whole[0]) * f64::from(whole[1]) <= f64::from(max_pixels);
    let size = if fits { whole } else { sides.map(cut) };
    size.map(|side| side.max(1.0) as u32)
}

/// The scale a `w` × `h` pt page separates at in bands: `scale`, within the renderer's side
/// limit across the page and [`MAX_BANDED_PIXELS`]. Down the page there is no side limit.
fn banded_scale(w: f32, h: f32, scale: f32) -> f32 {
    let (w, h) = (w.max(1.0), h.max(1.0));
    // The margin keeps the floored size under the cap despite f32 rounding.
    let cap = MAX_BANDED_PIXELS * 0.999;
    let by_area = (cap / (w * h)).sqrt();
    let mut s = scale.min(by_area).min(MAX_SIDE as f32 / w);
    // A side scaled under one pixel still renders one, so the other side alone must fit.
    if w * s < 1.0 {
        s = s.min(cap / h);
    }
    if h * s < 1.0 {
        s = s.min(cap / w);
    }
    if s.is_finite() && s > 0.0 { s } else { f32::MIN_POSITIVE }
}

/// The scale a `w` × `h` pt page separates at: `scale`, within [`MAX_PLATE_PIXELS`] and
/// [`MAX_SIDE`].
fn plate_scale(w: f32, h: f32, scale: f32) -> f32 {
    plate_scale_within(w, h, scale, MAX_PLATE_PIXELS)
}

fn plate_scale_within(w: f32, h: f32, scale: f32, max_pixels: f32) -> f32 {
    let (w, h) = (w.max(1.0), h.max(1.0));
    let by_area = (max_pixels / (w * h)).sqrt();
    let by_side = MAX_SIDE as f32 / w.max(h);
    let s = scale.min(by_area).min(by_side);
    if s.is_finite() && s > 0.0 { s } else { f32::MIN_POSITIVE }
}

pub(crate) fn fallback(fallback: &Fallback) -> Result<(Option<CmykSimulation>, Conversion), Error> {
    let (conversion, icc): (CmsConversion, &[u8]) = match fallback {
        Fallback::DeviceFormulas => return Ok((None, Conversion::DeviceFormulas)),
        Fallback::Fogra39 => (CmsConversion::fogra39(), craft_cms::builtin::COATED_FOGRA39_ICC),
        Fallback::Profile(icc) => (CmsConversion::new(icc)?, icc),
    };
    let simulation = conversion.simulation(icc);
    let profile = simulation.description().unwrap_or("unnamed CMYK profile").to_string();
    Ok((Some(simulation), Conversion::Fallback { profile }))
}

/// Spot inks reported while a page renders, in the order first painted, each with its sRGB
/// appearance at 100%.
#[derive(Default)]
struct SpotLog {
    order: Vec<(PdfInk, [u8; 3])>,
    seen: HashSet<PdfInk>,
}

fn spot_sink(log: &Arc<Mutex<SpotLog>>) -> InkSinkFn {
    let log = log.clone();
    Arc::new(move |ink: &PdfInk, appearance: &dyn Fn(f32) -> [u8; 3]| {
        let mut log = log.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if log.seen.contains(ink) || log.order.len() >= MAX_LISTED_SPOTS {
            return;
        }
        log.seen.insert(ink.clone());
        log.order.push((ink.clone(), appearance(1.0)));
    })
}

/// A text string entry of `dict`, without control characters and at most [`MAX_CONDITION`]
/// characters long; `None` when missing or blank.
fn text_entry(dict: &Dict<'_>, key: &[u8]) -> Option<String> {
    let s = dict.get::<PdfText<'_>>(key)?;
    let text: String = pdf_text(s.as_bytes()).chars().filter(|c| !c.is_control()).take(MAX_CONDITION).collect();
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_string())
}

/// A PDF text string (ISO 32000-2 §7.9.2.2): UTF-16BE or UTF-8 after its byte order mark, else
/// PDFDocEncoding, read here as Latin-1 (they differ only in rarely used punctuation).
pub(crate) fn pdf_text(bytes: &[u8]) -> String {
    if let Some(utf16) = bytes.strip_prefix(&[0xFE, 0xFF]) {
        let units: Vec<u16> = utf16.as_chunks::<2>().0.iter().map(|c| u16::from_be_bytes(*c)).collect();
        return String::from_utf16_lossy(&units);
    }
    if let Some(utf8) = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        return String::from_utf8_lossy(utf8).into_owned();
    }
    bytes.iter().map(|b| char::from(*b)).collect()
}

/// The printing condition of page `page` (ISO 32000-2 §14.11.5): of the page's own
/// `/OutputIntents` (PDF 2.0), else the catalog's, the first whose `/DestOutputProfile` is a
/// CMYK profile craft-cms converts into, a `GTS_PDFX` intent before the others.
pub(crate) fn output_intent(pdf: &Pdf, page: usize) -> Option<(CmykSimulation, Conversion)> {
    let (intent, conversion, icc) = intent_condition(pdf, page)?;
    let simulation = conversion.simulation(&icc);
    let condition = text_entry(&intent, OUTPUT_CONDITION_IDENTIFIER);
    let profile = simulation
        .description()
        .map(str::to_string)
        .or_else(|| text_entry(&intent, OUTPUT_CONDITION))
        .or_else(|| condition.clone())
        .unwrap_or_else(|| "unnamed CMYK profile".to_string());
    Some((simulation, Conversion::OutputIntent { profile, condition }))
}

/// The output intent [`output_intent`] picks, its printing condition and its profile's bytes.
fn intent_condition<'a>(pdf: &'a Pdf, page: usize) -> Option<(Dict<'a>, CmsConversion, Vec<u8>)> {
    output_intents(pdf, page).into_iter().find_map(|intent| {
        let icc = intent.get::<Stream<'_>>(DEST_OUTPUT_PROFILE)?.decoded_within(MAX_PROFILE_BYTES).ok()?;
        let conversion = CmsConversion::new(&icc).ok()?;
        Some((intent, conversion, icc.into_owned()))
    })
}

/// The output intent [`output_intent`] picks, as written in the PDF.
#[cfg(feature = "flatten")]
pub(crate) struct IntentProfile {
    pub icc: Vec<u8>,
    pub identifier: Option<String>,
    pub condition: Option<String>,
    pub registry_name: Option<String>,
    pub info: Option<String>,
}

/// The output intent [`output_intent`] picks: its profile bytes and entries, to write the same
/// intent again.
#[cfg(feature = "flatten")]
pub(crate) fn output_intent_profile(pdf: &Pdf, page: usize) -> Option<IntentProfile> {
    output_intents(pdf, page).iter().find_map(|intent| {
        let icc = intent.get::<Stream<'_>>(DEST_OUTPUT_PROFILE)?.decoded_within(MAX_PROFILE_BYTES).ok()?;
        if *icc != *craft_cms::builtin::COATED_FOGRA39_ICC && CmsConversion::new(&icc).is_err() {
            return None;
        }
        Some(IntentProfile {
            icc: icc.into_owned(),
            identifier: text_entry(intent, OUTPUT_CONDITION_IDENTIFIER),
            condition: text_entry(intent, OUTPUT_CONDITION),
            registry_name: text_entry(intent, b"RegistryName"),
            info: text_entry(intent, b"Info"),
        })
    })
}

/// The page's own `/OutputIntents` (PDF 2.0), else the catalog's, a `GTS_PDFX` intent first.
fn output_intents(pdf: &Pdf, page: usize) -> Vec<Dict<'_>> {
    fn list<'a>(intents: Option<Array<'a>>) -> Vec<Dict<'a>> {
        intents.iter().flat_map(|a| a.iter::<Dict<'a>>()).take(MAX_OUTPUT_INTENTS).collect()
    }
    let xref = pdf.xref();
    let mut listed = list(pdf.pages().get(page).and_then(|p| p.raw().get::<Array<'_>>(OUTPUT_INTENTS)));
    if listed.is_empty() {
        listed = list(xref.get::<Dict<'_>>(xref.root_id()).and_then(|catalog| catalog.get::<Array<'_>>(OUTPUT_INTENTS)));
    }
    // A stable sort: the PDF/X intent first, the others in their order.
    listed.sort_by_key(|d| d.get::<Name<'_>>(S).is_none_or(|s| s.as_ref() != b"GTS_PDFX"));
    listed
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 40 × 40 pt page: a black disc with anti-aliased edges, a spot square overprinting it.
    fn disc_and_spot() -> Vec<u8> {
        let content = "0 0 0 1 k 20 4 m 29 4 36 11 36 20 c 36 29 29 36 20 36 c 11 36 4 29 4 20 c 4 11 11 4 20 4 c f                        /GS0 gs /CS0 cs 0.5 scn 10.3 10.3 19.4 19.4 re f";
        let resources = "/ColorSpace << /CS0 [/Separation /Gold /DeviceCMYK << /FunctionType 2 /Domain [0 1]                          /C0 [0 0 0 0] /C1 [0 0.3 1 0] /N 1 >>] >> /ExtGState << /GS0 << /op true >> >>";
        let mut out = b"%PDF-1.7
1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj
"
        .to_vec();
        out.extend_from_slice(
            b"2 0 obj << /Type /Pages /Kids [3 0 R] /Count 1 >> endobj
",
        );
        out.extend_from_slice(
            format!(
                "3 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 40 40] /Contents 4 0 R /Resources << {resources} >> >> endobj
"
            )
            .as_bytes(),
        );
        out.extend_from_slice(
            format!(
                "4 0 obj << /Length {} >> stream
{content}
endstream endobj
",
                content.len()
            )
            .as_bytes(),
        );
        out.extend_from_slice(
            b"trailer << /Root 1 0 R >>
%%EOF",
        );
        out
    }

    #[test]
    fn bands_join_into_the_page_rendered_whole() {
        let pdf = disc_and_spot();
        let whole = plates(&pdf, 0, 216.0, &Options::default()).unwrap();
        assert_eq!((whole.width, whole.height, whole.planes.len()), (120, 120, 5));
        let mut joined = vec![Vec::new(); 5];
        let mut tops = Vec::new();
        separate(&pdf, 0, 216.0, &Options::default(), plate_scale, BandLimit { pixels: MAX_PLATE_PIXELS, rows: Some(7) }, &mut |band: Band| {
            assert_eq!((band.plates.width, band.page_height, band.plates.inks.len()), (120, 120, 5));
            tops.push((band.top, band.plates.height));
            for (plane, part) in joined.iter_mut().zip(&band.plates.planes) {
                plane.extend_from_slice(part);
            }
            ControlFlow::Continue(())
        })
        .unwrap();
        assert_eq!(tops.len(), 18, "17 bands of 7 rows and one of 1: {tops:?}");
        assert_eq!(tops.last(), Some(&(119, 1)));
        assert!(whole.planes.iter().any(|p| p.iter().any(|t| *t > 0 && *t < 255)), "the disc's edge is anti-aliased");
        assert_eq!(joined, whole.planes, "no seam between bands");
    }

    #[test]
    fn bands_reach_resolutions_past_the_plate_cap_and_can_stop() {
        let pdf = disc_and_spot();
        // The public whole-page limit still reduces a production-sized request without rendering it.
        assert!(plate_scale(40.0, 40.0, 3700.0 / 72.0) < 3700.0 / 72.0);
        let cap = 40_000.0;
        assert_eq!(MAX_PLATE_PIXELS, 4_000_000.0);
        // Exactly N pixels keep their scale; N + 1 must reduce it before dimensions floor.
        assert_eq!(plate_scale_within(200.0, 200.0, 1.0, cap), 1.0);
        assert!(plate_scale_within(13.0, 3077.0, 1.0, cap) < 1.0);

        // 40 pt at 370 dpi is 205 pixels a side, past the small plate cap.
        let mut whole = None;
        separate(
            &pdf,
            0,
            370.0,
            &Options::default(),
            |w, h, scale| plate_scale_within(w, h, scale, cap),
            BandLimit { pixels: cap, rows: Some(u32::MAX) },
            &mut |band: Band| {
                whole = Some(band.plates);
                ControlFlow::Break(())
            },
        )
        .unwrap();
        let whole = whole.unwrap();
        assert!(whole.dpi < 370.0);
        assert!((whole.dpi - 360.0).abs() < 0.01);
        assert_eq!((whole.width, whole.height), (200, 200));
        let mut bands = Vec::new();
        separate(&pdf, 0, 370.0, &Options::default(), banded_scale, BandLimit { pixels: cap, rows: None }, &mut |band| {
            let p = &band.plates;
            assert!((p.width * p.height) as f32 <= cap);
            bands.push((band.top, p.height, p.width, p.dpi, band.page_height));
            ControlFlow::Continue(())
        })
        .unwrap();
        let &(_, _, width, dpi, page_height) = bands.first().unwrap();
        assert_eq!((width, page_height), (205, 205));
        assert!((dpi - 370.0).abs() < 0.01);
        assert_eq!(bands.iter().map(|b| b.1).sum::<u32>(), 205);
        assert_eq!(bands.iter().map(|b| (b.0, b.1)).collect::<Vec<_>>(), [(0, 195), (195, 10)]);

        let mut seen = 0;
        separate(&pdf, 0, 370.0, &Options::default(), banded_scale, BandLimit { pixels: cap, rows: None }, &mut |_| {
            seen += 1;
            ControlFlow::Break(())
        })
        .unwrap();
        assert_eq!(seen, 1);
        assert!(matches!(
            separate(&pdf, 0, f32::NAN, &Options::default(), banded_scale, BandLimit { pixels: cap, rows: None }, &mut |_| ControlFlow::Continue(()),),
            Err(Error::InvalidDpi)
        ));
    }

    /// A page with `entries` (its boxes and rotation), black from the origin to (10, 10).
    fn black_corner(entries: &str) -> Vec<u8> {
        let content = "0 0 0 1 k 0 0 10 10 re f";
        let mut out = b"%PDF-1.7
1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj
"
        .to_vec();
        out.extend_from_slice(
            b"2 0 obj << /Type /Pages /Kids [3 0 R] /Count 1 >> endobj
",
        );
        out.extend_from_slice(
            format!(
                "3 0 obj << /Type /Page /Parent 2 0 R {entries} /Contents 4 0 R >> endobj
"
            )
            .as_bytes(),
        );
        out.extend_from_slice(
            format!(
                "4 0 obj << /Length {} >> stream
{content}
endstream endobj
",
                content.len()
            )
            .as_bytes(),
        );
        out.extend_from_slice(
            b"trailer << /Root 1 0 R >>
%%EOF",
        );
        out
    }

    #[test]
    fn a_page_past_the_renderers_height_limit_separates_in_bands() {
        // A strip black at its foot. At 600 dpi it is 83 × 16 666 pixels: past `MAX_SIDE` down the page.
        let pdf = black_corner("/MediaBox [0 0 10 2000]");
        let mut rows = 0;
        let mut bands = 0;
        let mut black_rows = Vec::new();
        plates_in_bands(&pdf, 0, 600.0, &Options::default(), |band| {
            let p = &band.plates;
            assert_eq!((p.width, band.page_height), (83, 16_666));
            let k = p.plane(InkId::process(crate::Process::Black)).unwrap();
            for (y, row) in k.chunks(p.width as usize).enumerate() {
                if row.iter().all(|t| *t == 255) {
                    black_rows.push(band.top + y as u32);
                }
            }
            rows += p.height;
            bands += 1;
            ControlFlow::Continue(())
        })
        .unwrap();
        assert_eq!((rows, bands), (16_666, 3), "bands of at most MAX_SIDE rows");
        // The square's top edge is 1990 pt down, row 16 583.3: rows 16 584 to the last are solid.
        assert_eq!(black_rows.first(), Some(&16_584), "{:?}", &black_rows[..black_rows.len().min(3)]);
        assert_eq!(black_rows.len(), 82);
    }

    fn at_origin(w: f32, h: f32) -> [Side; 2] {
        page_sides((w, h), &Rect::new(0.0, 0.0, f64::from(w), f64::from(h)), 1.0, false)
    }

    #[test]
    fn banded_scale_keeps_the_side_and_area_limits() {
        assert_eq!(banded_scale(40.0, 40.0, 10.0), 10.0);
        assert!(612.0 * banded_scale(612.0, 792.0, 2400.0 / 72.0) <= MAX_SIDE as f32);
        let s = banded_scale(100.0, 1.0e6, 10.0);
        assert!(100.0 * 1.0e6 * s * s <= MAX_BANDED_PIXELS * 1.0001);
        assert!(banded_scale(0.0, f32::NAN, 1.0) > 0.0);
        // A 1 pt wide, very tall page: its width floors to one pixel, which the cap still counts.
        let s = banded_scale(1.0, 1.0e9, 1.0);
        let [width, height] = page_pixels(at_origin(1.0, 1.0e9), s, f32::INFINITY).map(u64::from);
        assert!(width * height <= MAX_BANDED_PIXELS as u64);
        // A page whose exact area scale rounds up in f32 by a pixel row.
        let s = banded_scale(17.0, 15_058_824.0, 1.0);
        let [width, height] = page_pixels(at_origin(17.0, 15_058_824.0), s, f32::INFINITY).map(u64::from);
        assert!(width * height <= MAX_BANDED_PIXELS as u64);
    }

    #[test]
    fn a_page_side_of_whole_pixels_keeps_every_one() {
        // Page sizes as exact fractions of a point: (width, height, denominator).
        let inches = |w: u64, h: u64| (w * 72, h * 72, 100); // hundredths of an inch
        let mm = |w: u64, h: u64| (w * 36, h * 36, 1270); // hundredths of a millimetre
        let points = |w: u64, h: u64| (w, h, 1000); // thousandths of a point
        let papers = [
            inches(850, 1100),  // Letter
            inches(850, 1400),  // Legal
            inches(1100, 1700), // Tabloid
            inches(350, 200),   // US business card
            inches(600, 400),   // postcard
            mm(84100, 118900),  // A0
            mm(29700, 42000),   // A3
            mm(21000, 29700),   // A4
            mm(14800, 21000),   // A5
            mm(10500, 14800),   // A6
            mm(35300, 50000),   // B3
            mm(25000, 35300),   // B4
            mm(17600, 25000),   // B5
            mm(8500, 5500),     // EU business card
            mm(8560, 5398),     // ID-1 card
            mm(12700, 25400),   // whole inches in millimetres
            points(216000, 216000),
            points(595276, 841890), // A4 as PDFs write it
            points(612500, 792250),
        ];
        let resolutions = [72_u16, 96, 100, 144, 150, 200, 240, 250, 254, 300, 350, 360, 400, 508, 600, 720, 900, 1200, 1270, 1800, 2400];
        let (mut kept, mut cut) = (0, 0);
        for (w, h, unit) in papers.into_iter().flat_map(|(w, h, unit)| [(w, h, unit), (h, w, unit)]) {
            // As the PDF reader gives them.
            let [width, height] = [w, h].map(|side| (side as f64 / unit as f64) as f32);
            for dpi in resolutions {
                let scale = f32::from(dpi) / 72.0;
                if banded_scale(width, height, scale) < scale {
                    continue;
                }
                let size = page_pixels(at_origin(width, height), scale, MAX_BANDED_PIXELS);
                for (exact, side, got) in [(w, width, size[0]), (h, height, size[1])] {
                    let (pixels, whole) = (exact * u64::from(dpi), unit * 72);
                    let at = format!("{side} pt at {dpi} dpi");
                    assert_eq!(u64::from(got), pixels / whole, "{at}");
                    if pixels.is_multiple_of(whole) {
                        kept += 1;
                    } else {
                        assert_eq!(got, (side * scale).floor() as u32, "a part of a pixel is still cut: {at}");
                        cut += 1;
                    }
                }
            }
        }
        assert!(kept > 100 && cut > 100, "{kept} whole sides, {cut} fractional");
    }

    #[test]
    fn a_side_of_whole_pixels_keeps_every_one_wherever_its_box_lies() {
        // In hundredths of a point: where the box starts, and its sides.
        let starts = [0_i64, 850, 3637, 49085, 79890, 88184, 90000, -3637, -90000, 1_400_007];
        let lengths = [7200_i64, 14400, 21600, 23592, 61200, 79200, 10013, 29764, 59528, 84189];
        // `/UserUnit` as a fraction. 6/5 is not exact in `f32`.
        let units = [(1_i64, 1_i64), (2, 1), (6, 5)];
        let point = |hundredths: i64| f64::from((hundredths as f64 / 100.0) as f32);
        let (mut kept, mut cut) = (0, 0);
        let sizes = lengths.into_iter().flat_map(|w| lengths.map(|h| (w, h)));
        for ((w, h), (x, y)) in sizes.flat_map(|size| starts.into_iter().zip(starts.into_iter().rev()).map(move |start| (size, start))) {
            // As the PDF reader rounds them.
            let page_box = Rect::new(point(x), point(y), point(x + w), point(y + h));
            for ((num, den), turned) in units.into_iter().flat_map(|unit| [(unit, false), (unit, true)]) {
                let unit = (num as f64 / den as f64) as f32;
                let side = |length: f64| length as f32 * unit;
                let (mut size, mut exact) = ((side(page_box.width()), side(page_box.height())), [w, h]);
                if turned {
                    size = (size.1, size.0);
                    exact.reverse();
                }
                for dpi in [72_u16, 100, 150, 300, 600, 1200, 2400] {
                    let sides = page_sides(size, &page_box, unit, turned);
                    let scale = f32::from(dpi) / 72.0;
                    let got = page_pixels(sides, scale, f32::INFINITY);
                    for ((exact, side), got) in exact.into_iter().zip(sides).zip(got) {
                        let (pixels, whole) = (exact * num * i64::from(dpi), 7200 * den);
                        assert_eq!(i64::from(got), pixels / whole, "{} pt at {dpi} dpi, {page_box:?}, unit {unit}, turned {turned}", side.length);
                        if pixels % whole == 0 {
                            kept += 1;
                        } else {
                            cut += 1;
                        }
                    }
                }
            }
        }
        assert!(kept > 1000 && cut > 1000, "{kept} whole sides, {cut} fractional");
    }

    #[test]
    fn a_plate_keeps_to_the_plate_limit_and_a_banded_page_to_its_own() {
        let plate = BandLimit { pixels: MAX_PLATE_PIXELS, rows: Some(u32::MAX) }.page_limit();
        let banded = BandLimit { pixels: MAX_PLATE_PIXELS, rows: None }.page_limit();
        // The plate limit lowers the scale until both sides are within `f32` error of 973 × 4111,
        // three pixels more than the limit.
        let page_box = Rect::new(8000.0, 8000.0, 8973.0, 12_111.0);
        let (w, h) = (page_box.width() as f32, page_box.height() as f32);
        let scale = plate_scale(w, h, 1.0);
        let area = |limit: f32| page_pixels(page_sides((w, h), &page_box, 1.0, false), scale, limit).map(u64::from).iter().product::<u64>();
        assert!(area(plate) <= MAX_PLATE_PIXELS as u64);
        assert!(area(banded) > MAX_PLATE_PIXELS as u64);
    }

    #[test]
    fn bands_cover_a_page_whose_height_rounds_short_of_a_whole_number() {
        // 216 pt at 150 dpi is 450 rows, 449.99997 in `f32`.
        let mut rows = 0;
        let mut last = Vec::new();
        plates_in_bands(&black_corner("/MediaBox [0 0 10 216]"), 0, 150.0, &Options::default(), |band| {
            assert_eq!(band.page_height, 450);
            rows += band.plates.height;
            let k = band.plates.plane(InkId::process(crate::Process::Black)).unwrap();
            last = k[k.len() - band.plates.width as usize..].to_vec();
            ControlFlow::Continue(())
        })
        .unwrap();
        assert_eq!(rows, 450);
        assert!(last.iter().all(|t| *t > 250), "the page's foot is in the last row: {last:?}");
    }

    #[test]
    fn a_turned_page_with_a_crop_box_far_from_the_origin_keeps_its_columns() {
        // The page's width is the crop box's height, 144 pt.
        let pdf = black_corner("/MediaBox [0 0 900 1100] /CropBox [0 881.84 10 1025.84] /Rotate 90");
        let p = plates(&pdf, 0, 150.0, &Options::default()).unwrap();
        assert_eq!((p.width, p.height), (300, 20));
    }
}
