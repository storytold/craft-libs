//! The pure model of the size dialogs: a pixel size, the linked width, height and resolution fields of Image Size and
//! Canvas Size, and the two size rules of the export dialogs. It reads no egui and draws nothing; the dialogs show
//! `LinkedSize` through `UnitSelect` rows, one per field.

use crate::runtime::env::{ColumnSize, UnitKind};
use craft_behavior::{EditEvents, EditedPart, PixelSize, newer_or_start};
use std::ops::RangeInclusive;

/// The engine's greatest document side, in pixels.
pub const MAX_DOCUMENT_SIDE: f64 = 300_000.0;
/// The least and greatest resolution, in pixels per inch.
const PPI_RANGE: RangeInclusive<f64> = 1.0..=30_000.0;
/// The resolution of a document whose dialog names none, in pixels per inch.
const DEFAULT_RESOLUTION: f64 = 72.0;
/// The greatest scale of [`resize_from_scale`], in percent.
const MAX_SCALE: f64 = 1000.0;
/// The greatest scale of Export As, in percent: Scale, Width and Height all stop at 7500 percent of the source, as
/// measured in the reference application. The 300,000 pixel side limit still applies on top.
pub const EXPORT_MAX_SCALE: f64 = 7500.0;
/// The least scale of an export, in percent.
const MIN_SCALE: f64 = 1.0;
const PERCENT: f64 = 100.0;

/// The pixels of `size` along `field`.
fn pixels_along(size: PixelSize, field: Side) -> f64 {
    f64::from(match field {
        Side::Width => size.width,
        Side::Height => size.height,
    })
}

/// Why a size was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum SizeError {
    /// The scale is not within 1 percent and the greatest scale of the dialog.
    Scale,
    /// A side is not within 1 to 300,000 pixels, or is not a number.
    Pixels,
}

/// The output size at `scale` percent (1 to 1000) of a `source` size: each side scaled and rounded, at least 1 pixel
/// (a source side under 1 counts as 1). A scale outside the range is [`SizeError::Scale`]; a side over 300,000 pixels
/// is [`SizeError::Pixels`].
pub fn resize_from_scale(source: PixelSize, scale: f64) -> Result<PixelSize, SizeError> {
    resize_from_scale_up_to(source, scale, MAX_SCALE)
}

/// [`resize_from_scale`] with `max_scale` as the greatest scale, in percent: Export As takes [`EXPORT_MAX_SCALE`].
pub fn resize_from_scale_up_to(source: PixelSize, scale: f64, max_scale: f64) -> Result<PixelSize, SizeError> {
    if !scale.is_finite() || !(MIN_SCALE..=max_scale).contains(&scale) {
        return Err(SizeError::Scale);
    }
    let side = |source: u32| (f64::from(source.max(1)) * scale / PERCENT).round().max(1.0);
    let (width, height) = (side(source.width), side(source.height));
    if width > MAX_DOCUMENT_SIDE || height > MAX_DOCUMENT_SIDE {
        return Err(SizeError::Pixels);
    }
    Ok(PixelSize::new(width as u32, height as u32))
}

/// The output size after the user typed `width` (`edited_width`) or `height`: the typed side is rounded and must be 1
/// to 300,000 pixels. With `lock` the other side follows the source's aspect (at least 1 pixel, same range);
/// otherwise it keeps its value (same range). Returns the size and the scale it amounts to, in percent of the edited
/// side.
pub fn resize_from_side(source: PixelSize, width: f64, height: f64, lock: bool, edited_width: bool) -> Result<(PixelSize, f64), SizeError> {
    let (source_width, source_height) = (f64::from(source.width.max(1)), f64::from(source.height.max(1)));
    let (width, height) = if edited_width {
        let width = finite_pixels(width)?;
        let height = if lock { finite_pixels((source_height * width / source_width).max(1.0))? } else { finite_pixels(height)? };
        (width, height)
    } else {
        let height = finite_pixels(height)?;
        let width = if lock { finite_pixels((source_width * height / source_height).max(1.0))? } else { finite_pixels(width)? };
        (width, height)
    };
    let scale = if edited_width { width / source_width * PERCENT } else { height / source_height * PERCENT };
    Ok((PixelSize::new(width as u32, height as u32), scale))
}

fn finite_pixels(value: f64) -> Result<f64, SizeError> {
    if value.is_finite() && (1.0..=MAX_DOCUMENT_SIDE).contains(&value) { Ok(value.round()) } else { Err(SizeError::Pixels) }
}

/// Whole pixels from `pixels`, at least one and at most `max_side`; `fallback` for a value that is not a number.
fn clamp_pixels(pixels: f64, max_side: f64, fallback: u32) -> u32 {
    if pixels.is_finite() { pixels.round().clamp(1.0, max_side) as u32 } else { fallback }
}

/// Which side of the size a field edits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Side {
    Width,
    Height,
}

/// Whether `unit` measures pixels (pixels or percent of the opening size) rather than a physical length.
fn is_pixel_unit(unit: UnitKind) -> bool {
    matches!(unit, UnitKind::Pixels | UnitKind::Percent)
}

/// Pixels per inch in one of a resolution unit; `None` for a kind that is not a resolution.
fn resolution_per_inch(unit: UnitKind) -> Option<f64> {
    match unit {
        UnitKind::PixelsPerInch => Some(1.0),
        UnitKind::PixelsPerCentimetre => UnitKind::Centimetres.per_inch(UnitKind::POINTS_PER_INCH),
        _ => None,
    }
}

/// The width or height the user typed last in a [`LinkedSize`], while the size it made stands: what a recorded step
/// keeps of an edit, so that played on an image of another size it does what the user asked for, not the size this
/// image got (a width alone keeps the other image's proportions, a percentage scales it by that much).
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct TypedSide {
    /// Whether the width was typed; else the height.
    pub width: bool,
    /// The value as typed, in `unit` (the change in size, in a relative size).
    pub value: f64,
    /// The unit it was typed in: the shared unit, or Columns for a width in columns.
    pub unit: UnitKind,
    /// Whether this remains a single-side edit made with Resample and the link on.
    /// An explicit edit to both dimensions clears this, and later link toggles do not rewrite it.
    pub constrained: bool,
}

/// A value typed in a width or height field, with the state it produced.
#[derive(Clone, Debug, PartialEq)]
struct Typed {
    side: Side,
    value: f64,
    unit: UnitKind,
    relative: bool,
    size: PixelSize,
    ppi: f64,
    constrained: bool,
    together: bool,
    /// Whether the requested physical size could be achieved within the resolution range.
    accepted: bool,
}

/// The width, height and resolution of Image Size, Canvas Size, export and Save for Web, linked so that a change in
/// one field changes the others the way Photoshop's dialog does.
///
/// A dialog shows each field as a `UnitSelect` over the value `width()`, `height()` or `resolution()` returns and
/// the unit `unit()` or `resolution_unit()` returns. A value the user commits goes to `set_width`, `set_height` or
/// `set_resolution`, and a unit the user picks goes to `set_unit` or `set_resolution_unit`; the model converts, so
/// the field always shows the pixel size in its unit. Percent is relative to the opening size. With the lock on, a
/// side scales the other by the opening ratio. A value typed in a physical unit shows back exactly while the pixel
/// size it made stands (72.27 pt at 72 ppi is 72 pixels and still reads 72.27 pt).
#[derive(Clone, Debug, PartialEq)]
pub struct LinkedSize {
    original: PixelSize,
    original_ppi: f64,
    current: PixelSize,
    ppi: f64,
    unit: UnitKind,
    resolution_unit: UnitKind,
    lock: bool,
    resampling: bool,
    relative: bool,
    chain: bool,
    points_per_inch: f64,
    /// The document's column size, which makes Columns a width unit; `None` offers no Columns.
    columns: Option<ColumnSize>,
    /// Whether the width shows Columns while the height keeps `unit`. Only ever on with `columns` set.
    width_in_columns: bool,
    typed: Option<Typed>,
    edited_side: Option<Side>,
    multiple_sides_edited: bool,
    /// The paper's width and height in inches that the pixel size was rounded from.
    paper: Option<[f64; 2]>,
    /// The greatest side the fields take, in pixels.
    max_side: f64,
    /// Whether linked sides are made smaller together when the scaled one would pass `max_side`.
    fits_linked: bool,
}

/// The part of a [`LinkedSize`] that a typed width, height or resolution changes. The units, the link, Resample and
/// Relative have controls of their own and are left out.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct SizePart {
    current: PixelSize,
    ppi: f64,
    typed: Option<Typed>,
    edited_side: Option<Side>,
    multiple_sides_edited: bool,
}

impl SizePart {
    /// The pixel size of the part.
    pub(super) fn pixels(&self) -> PixelSize {
        self.current
    }

    /// The part `start` with what another control changed since the edit `left` the part, where `now` is the current part.
    /// The flag `was_linked` is true when the sides were linked as the edit left the part, and `is_linked` when they are
    /// linked now. Linking the sides sets the width again so that the height follows it, which is no change of the width.
    pub(super) fn merged(start: &Self, left: &Self, now: &Self, (was_linked, is_linked): (bool, bool)) -> Self {
        let mut now = now.clone();
        if is_linked && !was_linked {
            now.typed.clone_from(&left.typed);
            now.edited_side = left.edited_side;
            now.multiple_sides_edited = left.multiple_sides_edited;
        }
        let moved = SizePart { ppi: newer_or_start(&start.ppi, &left.ppi, &now.ppi), ..now.clone() };
        Self::merged_as(start, left, &now, &moved, was_linked && is_linked)
    }

    /// [`merged`](Self::merged) where the part `moved` stands for `now` at the resolution that the result has.
    fn merged_as(start: &Self, left: &Self, now: &Self, moved: &Self, linked: bool) -> Self {
        // A side that was set in the meantime is a change, also where it is rounded to the pixels that it had.
        let set = now.typed.as_ref().filter(|_| now.typed != left.typed).map(|typed| typed.side);
        let is_same = [
            left.current.width == now.current.width && set != Some(Side::Width),
            left.current.height == now.current.height && set != Some(Side::Height),
        ];
        let current = merged_sides(start.current, is_same, moved.current, linked);
        let typed = if now.typed == left.typed { &start.typed } else { &moved.typed };
        // A side typed in the meantime describes the merged size too: only the other side differs.
        let typed = typed.clone().map(|typed| if typed.size == moved.current { Typed { size: current, ..typed } } else { typed });
        SizePart {
            current,
            ppi: moved.ppi,
            typed,
            edited_side: if now.edited_side == left.edited_side { start.edited_side } else { now.edited_side },
            multiple_sides_edited: if now.multiple_sides_edited == left.multiple_sides_edited {
                start.multiple_sides_edited
            } else {
                now.multiple_sides_edited
            },
        }
    }
}

/// The size `start` with the sides that differ between `left` and `now`. A change of `linked` sides sets both of them, also
/// where one is rounded to the pixels that it had, so the result is then `now`.
pub(super) fn merged_pixels(start: PixelSize, left: PixelSize, now: PixelSize, linked: bool) -> PixelSize {
    merged_sides(start, [left.width == now.width, left.height == now.height], now, linked)
}

/// The size `start` with the sides of `now` that did not stay the same. The width comes first in `is_same`.
fn merged_sides(start: PixelSize, is_same: [bool; 2], now: PixelSize, linked: bool) -> PixelSize {
    let [width, height] = if linked { [is_same[0] && is_same[1]; 2] } else { is_same };
    PixelSize::new(if width { start.width } else { now.width }, if height { start.height } else { now.height })
}

impl LinkedSize {
    /// The part that a typed width, height or resolution changes.
    pub(super) fn part(&self) -> SizePart {
        SizePart {
            current: self.current,
            ppi: self.ppi,
            typed: self.typed.clone(),
            edited_side: self.edited_side,
            multiple_sides_edited: self.multiple_sides_edited,
        }
    }

    /// Writes `part` as it is, without the limits and the link of a typed number. While Resample is off, the size keeps the
    /// opening pixels.
    pub(super) fn put(&mut self, part: SizePart) {
        let SizePart { current, ppi, typed, edited_side, multiple_sides_edited } = part;
        self.current = if self.resampling { current } else { self.original };
        self.ppi = ppi;
        self.typed = typed;
        self.edited_side = edited_side;
        self.multiple_sides_edited = multiple_sides_edited;
    }

    /// What a cancel puts back after another control changed the part `left` of the edit to `now`: see [`SizePart::merged`].
    /// With Resample on and a physical unit the pixels follow the resolution, so the sides are compared and merged as
    /// lengths: a length set during an edit of the resolution stays that length at the resolution from before the edit, and
    /// the length from before an edit comes back at a resolution set during it.
    fn merged(&self, start: &SizePart, left: &SizePart, now: &SizePart) -> SizePart {
        let ppi = newer_or_start(&start.ppi, &left.ppi, &now.ppi);
        let followed = SizePart { current: self.at_resolution(left, now.ppi).current, ..left.clone() };
        let mut moved = self.at_resolution(now, ppi);
        let typed = now.typed.as_ref().filter(|typed| {
            let stands = typed.size == now.current && typed.ppi == now.ppi;
            stands && typed.unit == self.side_unit(typed.side) && typed.relative == self.relative && now.typed != left.typed
        });
        if let Some(typed) = typed.filter(|_| self.resampling && ppi != now.ppi) {
            // The typed length gives the pixels without the rounding of the ones that it gave before.
            let mut size = self.clone();
            size.put(moved);
            size.edit(typed.side, typed.value);
            moved = size.part();
        }
        SizePart::merged_as(&self.at_resolution(start, ppi), &followed, now, &moved, self.is_linked())
    }

    /// `part` after the resolution is set to `ppi` pixels per inch.
    fn at_resolution(&self, part: &SizePart, ppi: f64) -> SizePart {
        if part.ppi == ppi {
            return part.clone();
        }
        let mut size = self.clone();
        size.put(part.clone());
        size.resolve(ppi);
        size.part()
    }

    /// Applies the `events` of the width, height or resolution field whose running gesture is in `edited`. A typed number
    /// goes through `set`. A canceled or empty edit puts back the exact size from before it, and keeps what another field
    /// changed in the meantime.
    pub(super) fn land(
        &mut self,
        edited: &mut EditedPart<SizePart>,
        events: &EditEvents<Option<f64>>,
        empty: bool,
        set: impl Fn(&mut LinkedSize, f64),
    ) {
        let mut part = self.part();
        edited.take_in(&part, |start, left, now| self.merged(start, left, now));
        let base = self.clone();
        let wrote = edited.land(events, empty, &mut part, |part, number| {
            let mut size = base.clone();
            size.put(part.clone());
            set(&mut size, number);
            *part = size.part();
        });
        if wrote {
            self.put(part);
        }
    }

    /// The document's column size (the Units preference's column width and gutter), which lets the width be shown in
    /// [`UnitKind::Columns`]. Without it the width offers no Columns.
    #[must_use]
    pub fn column_size(mut self, size: ColumnSize) -> Self {
        self.columns = Some(size);
        self
    }

    /// The column size the width converts Columns through, when it has one.
    pub fn columns(&self) -> Option<ColumnSize> {
        self.columns
    }

    /// The unit the width field shows: Columns while the width-only override is on, else the shared
    /// [`unit`](Self::unit).
    pub fn width_unit(&self) -> UnitKind {
        self.side_unit(Side::Width)
    }

    /// Shows the width in `unit`. Columns turns the width-only override on (and is refused without a column size);
    /// any other length turns it off and sets the shared unit as [`set_unit`](Self::set_unit) does. Returns `false`
    /// and changes nothing for a kind the width cannot show.
    pub fn set_width_unit(&mut self, unit: UnitKind) -> bool {
        if unit == UnitKind::Columns {
            if self.columns.is_some() {
                self.width_in_columns = true;
            }
            return self.columns.is_some();
        }
        let length = self.set_unit(unit);
        if length {
            self.width_in_columns = false;
        }
        length
    }

    /// Whether the resolution differs from the one the dialog opened with. The opening value is the clamped one
    /// (see [`opening_resolution`](Self::opening_resolution)), so a document whose own resolution lies outside the
    /// range reads unchanged until the user edits it, and the app keeps the document's value.
    pub fn resolution_changed(&self) -> bool {
        self.ppi != self.original_ppi
    }

    /// Fields for a document of size `original` at 72 ppi, in pixels and pixels per inch, locked, resampling and
    /// absolute, with the chain drawn.
    pub fn new(original: PixelSize) -> Self {
        LinkedSize {
            original,
            original_ppi: DEFAULT_RESOLUTION,
            current: original,
            ppi: DEFAULT_RESOLUTION,
            unit: UnitKind::Pixels,
            resolution_unit: UnitKind::PixelsPerInch,
            lock: true,
            resampling: true,
            relative: false,
            chain: true,
            points_per_inch: UnitKind::POINTS_PER_INCH,
            columns: None,
            width_in_columns: false,
            typed: None,
            edited_side: None,
            multiple_sides_edited: false,
            paper: None,
            max_side: MAX_DOCUMENT_SIDE,
            fits_linked: false,
        }
    }

    /// The greatest side the width and height take, in pixels: [`MAX_DOCUMENT_SIDE`] unless a dialog has a lower
    /// limit of its own (Save for Web stops at 8192). Rounded and held to 1 to [`MAX_DOCUMENT_SIDE`]; a value that is
    /// not a number keeps the limit. It bounds the ranges and the sizes typed from now on; an opening size above it
    /// stays until the dialog sets a size.
    ///
    /// With a limit set here, linked sides keep their proportions at it: when a typed side would scale the other
    /// past the limit, the other stops at the limit and the typed side is made smaller to match. Without one, each
    /// side is clamped to [`MAX_DOCUMENT_SIDE`] on its own, as before.
    #[must_use]
    pub fn max_side(mut self, pixels: f64) -> Self {
        if pixels.is_finite() {
            self.max_side = pixels.round().clamp(1.0, MAX_DOCUMENT_SIDE);
            self.fits_linked = true;
        }
        self
    }

    /// The greatest side the width and height take, in pixels.
    pub fn side_limit(&self) -> f64 {
        self.max_side
    }

    /// The paper, `[width, height]` in inches, that the pixel size was rounded from (an ISO page given in
    /// millimetres). While a side's pixels are its paper side rounded at the current resolution, its field shows the
    /// paper side in a physical unit, so A3 at 300 ppi reads 297 mm rather than its 3508 pixels' 297.01 mm.
    #[must_use]
    pub fn paper(mut self, inches: Option<[f64; 2]>) -> Self {
        self.paper = inches;
        self
    }

    /// The paper the pixel size was rounded from, while a side still rounds from it at the current resolution.
    pub fn paper_size(&self) -> Option<[f64; 2]> {
        self.paper.filter(|_| self.paper_side(Side::Width).is_some() || self.paper_side(Side::Height).is_some())
    }

    /// The paper's length along `side` in inches, when the pixels along it are that length rounded.
    fn paper_side(&self, side: Side) -> Option<f64> {
        let [width, height] = self.paper?;
        let inches = match side {
            Side::Width => width,
            Side::Height => height,
        };
        ((inches * self.ppi).round() == pixels_along(self.current, side)).then_some(inches)
    }

    /// The resolution the document opens with, in pixels per inch, limited to `PPI_RANGE`. A value that is not a
    /// number keeps the default.
    pub fn opening_resolution(mut self, pixels_per_inch: f64) -> Self {
        if pixels_per_inch.is_finite() {
            let ppi = pixels_per_inch.clamp(*PPI_RANGE.start(), *PPI_RANGE.end());
            self.original_ppi = ppi;
            self.ppi = ppi;
        }
        self
    }

    /// The points in an inch of the Points and Picas units (the Point/Pica Size preference: 72, or 72.27 for
    /// traditional points). A value that is not positive keeps 72.
    pub fn points_per_inch(mut self, points_per_inch: f64) -> Self {
        if points_per_inch.is_finite() && points_per_inch > 0.0 {
            self.points_per_inch = points_per_inch;
        }
        self
    }

    /// Whether the dialog draws the chain that links width and height. Off, the sides never scale together
    /// (Canvas Size).
    pub fn chain(mut self, chain: bool) -> Self {
        self.chain = chain;
        self
    }

    /// Whether the dialog draws the chain.
    pub fn has_chain(&self) -> bool {
        self.chain
    }

    /// Keeps the aspect ratio when one side changes (the chain toggle).
    pub fn lock(&mut self, on: bool) {
        self.lock = on;
    }

    /// Whether the chain shows as linked: the model has a chain and its lock is on, or resampling is off (the pixel
    /// count is fixed, so the sides scale together).
    pub fn is_linked(&self) -> bool {
        !self.resampling || self.sides_scale_together()
    }

    /// Whether setting one side scales the other: only a model with a chain links its sides.
    fn sides_scale_together(&self) -> bool {
        self.chain && self.lock
    }

    /// Whether the pixel count may change: Image Size with Resample on, and always in Canvas Size. Turning it off
    /// puts back the opening pixel size, since the pixel count is fixed from then on.
    pub fn resampling(&mut self, on: bool) {
        self.resampling = on;
        if !on {
            self.current = self.original;
            self.typed = None;
            self.edited_side = None;
            self.multiple_sides_edited = false;
        }
    }

    /// Turns Resample on or off as Image Size's checkbox does: as [`resampling`](Self::resampling), and on the way off
    /// sides shown in pixels or percent switch to `physical`, so they still take a print size. Back on, the unit
    /// stays. A width in Columns leaves the shared unit as it is, and so does a `physical` that is not a physical
    /// length.
    pub fn check_resampling(&mut self, on: bool, physical: UnitKind) {
        self.resampling(on);
        if !on && !self.width_in_columns && is_pixel_unit(self.unit) && !is_pixel_unit(physical) {
            self.set_unit(physical);
        }
    }

    /// Whether the pixel count may change.
    pub fn is_resampling(&self) -> bool {
        self.resampling
    }

    /// A relative size (Canvas Size's Relative box): the fields show the change in size, not the size.
    pub fn relative(&mut self, on: bool) {
        self.relative = on;
    }

    /// Whether the fields show the change in size.
    pub fn is_relative(&self) -> bool {
        self.relative
    }

    /// The unit the height field shows, and the width field unless it shows Columns: what the results report.
    pub fn unit(&self) -> UnitKind {
        self.unit
    }

    /// Shows the width and height in `unit`. Returns `false` and changes nothing for a kind that is not a length.
    pub fn set_unit(&mut self, unit: UnitKind) -> bool {
        let length = unit.from_pixels(0.0, 1.0, self.ppi, self.points_per_inch).is_some();
        if length {
            self.unit = unit;
        }
        length
    }

    /// The unit the resolution field shows.
    pub fn resolution_unit(&self) -> UnitKind {
        self.resolution_unit
    }

    /// Shows the resolution in `unit`. Returns `false` and changes nothing for a kind that is not a resolution.
    pub fn set_resolution_unit(&mut self, unit: UnitKind) -> bool {
        let resolution = resolution_per_inch(unit).is_some();
        if resolution {
            self.resolution_unit = unit;
        }
        resolution
    }

    /// The pixel size being edited.
    pub fn pixels(&self) -> PixelSize {
        self.current
    }

    /// The pixel size the dialog opened with.
    pub fn original(&self) -> PixelSize {
        self.original
    }

    /// The resolution being edited, in pixels per inch.
    pub fn pixels_per_inch(&self) -> f64 {
        self.ppi
    }

    /// The width or height typed last, while the pixel size it made stands and its field still shows the unit it was
    /// typed in. A value typed in a physical unit also needs the resolution it was typed at; one in pixels or percent
    /// stands through a resolution change, which leaves the pixels. `None` once another field, the unit, Resample or
    /// Reset changed the size since.
    ///
    /// A dialog reports it beside [`is_linked`](Self::is_linked), so it is also `None` while the lock is not as it was
    /// when the value was typed: a width typed with the sides apart left the height, and reported as a linked width
    /// it would scale the height too.
    pub fn typed(&self) -> Option<TypedSide> {
        let typed = self.typed.as_ref()?;
        if typed.together != self.sides_scale_together() {
            return None;
        }
        self.reported_typed()
    }

    /// Returns the accepted edit and its original constraint even if the link has since changed.
    pub fn accepted_typed(&self) -> Option<TypedSide> {
        if !self.typed.as_ref()?.accepted {
            return None;
        }
        self.reported_typed()
    }

    fn reported_typed(&self) -> Option<TypedSide> {
        let typed = self.typed.as_ref()?;
        let stands = typed.unit == self.side_unit(typed.side)
            && typed.relative == self.relative
            && typed.size == self.current
            && (is_pixel_unit(typed.unit) || typed.ppi == self.ppi);
        stands.then_some(TypedSide { width: typed.side == Side::Width, value: typed.value, unit: typed.unit, constrained: typed.constrained })
    }

    /// Puts back the opening size and resolution.
    pub fn reset(&mut self) {
        self.current = self.original;
        self.ppi = self.original_ppi;
        self.typed = None;
        self.edited_side = None;
        self.multiple_sides_edited = false;
    }

    /// Whether the height field, and the width field while it shows the shared unit, take input: in pixels and
    /// percent they need Resample on, since only resampling changes the pixel count.
    pub fn is_editable(&self) -> bool {
        self.side_editable(Side::Height)
    }

    /// Whether the width field takes input: as [`is_editable`](Self::is_editable), with a Columns width counting as
    /// a physical size.
    pub fn is_width_editable(&self) -> bool {
        self.side_editable(Side::Width)
    }

    fn side_editable(&self, side: Side) -> bool {
        self.resampling || !is_pixel_unit(self.side_unit(side))
    }

    /// The unit `side`'s field shows.
    fn side_unit(&self, side: Side) -> UnitKind {
        if self.column_conversion(side).is_some() { UnitKind::Columns } else { self.unit }
    }

    /// The column size `side` converts through: the width's while it shows Columns.
    fn column_conversion(&self, side: Side) -> Option<ColumnSize> {
        self.columns.filter(|_| side == Side::Width && self.width_in_columns)
    }

    /// The width in the current unit (the change in width, in a relative size), unrounded.
    pub fn width(&self) -> f64 {
        self.shown(Side::Width)
    }

    /// The height in the current unit (the change in height, in a relative size), unrounded.
    pub fn height(&self) -> f64 {
        self.shown(Side::Height)
    }

    /// The resolution in the current resolution unit, unrounded.
    pub fn resolution(&self) -> f64 {
        self.ppi / self.resolution_factor()
    }

    /// The values the width field takes, in the current unit: from one pixel (the whole change, in a relative size)
    /// to the [side limit](Self::side_limit).
    pub fn width_range(&self) -> RangeInclusive<f64> {
        self.range(Side::Width)
    }

    /// The values the height field takes, in the current unit.
    pub fn height_range(&self) -> RangeInclusive<f64> {
        self.range(Side::Height)
    }

    /// The values the resolution field takes, in the current resolution unit.
    pub fn resolution_range(&self) -> RangeInclusive<f64> {
        let factor = self.resolution_factor();
        PPI_RANGE.start() / factor..=PPI_RANGE.end() / factor
    }

    /// Sets the width as typing `value` in its field does, in the current unit. A value that is not a number is
    /// ignored.
    ///
    /// With Resample off the pixel count is fixed: a width in pixels or percent cannot change, and a physical width
    /// changes the resolution instead.
    pub fn set_width(&mut self, value: f64) {
        self.edit(Side::Width, value);
    }

    /// Sets the height as typing `value` in its field does; see [`set_width`](LinkedSize::set_width).
    pub fn set_height(&mut self, value: f64) {
        self.edit(Side::Height, value);
    }

    /// Sets the resolution as typing `value` in its field does, in the current resolution unit. With Resample on and
    /// a physical unit the print size stays and the pixels follow the resolution (a side still on its paper is rounded
    /// from the paper); otherwise the pixel count stays.
    pub fn set_resolution(&mut self, value: f64) {
        if !value.is_finite() {
            return;
        }
        self.resolve((value * self.resolution_factor()).clamp(*PPI_RANGE.start(), *PPI_RANGE.end()));
    }

    /// Sets the resolution to `ppi` pixels per inch, with the pixels that follow it ([`set_resolution`](Self::set_resolution)).
    fn resolve(&mut self, ppi: f64) {
        let old = self.ppi;
        if self.resampling && !is_pixel_unit(self.unit) && old > 0.0 {
            let pixels = |side: Side| self.paper_side(side).map_or(pixels_along(self.current, side) * ppi / old, |inches| inches * ppi);
            let (width, height) = (pixels(Side::Width), pixels(Side::Height));
            self.current.width = clamp_pixels(width, self.max_side, self.current.width);
            self.current.height = clamp_pixels(height, self.max_side, self.current.height);
        }
        self.ppi = ppi;
    }

    fn resolution_factor(&self) -> f64 {
        resolution_per_inch(self.resolution_unit).unwrap_or(1.0)
    }

    fn range(&self, side: Side) -> RangeInclusive<f64> {
        let original = pixels_along(self.original, side);
        if self.relative {
            if is_pixel_unit(self.side_unit(side)) {
                // The field holds a delta. Bound the resulting size, using the opening side as the percent basis.
                let min = self.unit_value(side, 1.0 - original, original, true);
                let max = self.unit_value(side, self.max_side - original, original, true);
                return min..=max;
            }
            let limit = self.unit_value(side, self.max_side, original, true);
            -limit..=limit
        } else {
            let limit = self.unit_value(side, self.max_side, original, false);
            self.unit_value(side, 1.0, original, false).min(self.shown(side))..=limit
        }
    }

    /// `pixels` along `side` in the unit its field shows; a `relative` value is a change in size, which matters to
    /// Columns only (the gutter is counted between columns, not per column).
    fn unit_value(&self, side: Side, pixels: f64, original: f64, relative: bool) -> f64 {
        match self.column_conversion(side) {
            Some(columns) => columns.columns(pixels / self.ppi.max(1.0) * self.points_per_inch, relative),
            None => self.unit.from_pixels(pixels, original, self.ppi, self.points_per_inch).unwrap_or(pixels),
        }
    }

    /// A value of `side`'s field as pixels; the inverse of `unit_value`. `None` for a shared unit that is not a pixel
    /// or length unit.
    fn unit_pixels(&self, side: Side, value: f64, original: f64, relative: bool) -> Option<f64> {
        match self.column_conversion(side) {
            Some(columns) => Some(columns.points(value, relative) / self.points_per_inch * self.ppi.max(1.0)),
            None => self.unit.to_pixels(value, original, self.ppi, self.points_per_inch),
        }
    }

    /// The field's value in the current unit: the value typed last while the pixel size it made stands, else the
    /// pixel size converted.
    fn shown(&self, side: Side) -> f64 {
        if let Some(typed) = &self.typed
            && typed.side == side
            && typed.unit == self.side_unit(side)
            && typed.relative == self.relative
            && typed.size == self.current
            && typed.ppi == self.ppi
        {
            return typed.value;
        }
        if !self.relative
            && self.column_conversion(side).is_none()
            && let Some(inches) = self.paper_side(side)
            && let Some(per_inch) = self.unit.per_inch(self.points_per_inch)
        {
            return inches * per_inch;
        }
        let (current, original) = (pixels_along(self.current, side), pixels_along(self.original, side));
        self.unit_value(side, if self.relative { current - original } else { current }, original, self.relative)
    }

    fn edit(&mut self, side: Side, value: f64) {
        if !value.is_finite() {
            return;
        }
        let (current, original) = (pixels_along(self.current, side), pixels_along(self.original, side));
        let Some(pixels) = self.unit_pixels(side, value, original, self.relative) else { return };
        if self.edited_side.is_some_and(|edited| edited != side) {
            self.multiple_sides_edited = true;
        }
        self.edited_side = Some(side);
        self.typed = None;
        if !self.resampling {
            if !is_pixel_unit(self.side_unit(side)) && pixels > 0.0 {
                let requested_ppi = self.ppi * current / pixels;
                self.ppi = requested_ppi.clamp(*PPI_RANGE.start(), *PPI_RANGE.end());
                self.current = self.original;
                self.remember(side, value, PPI_RANGE.contains(&requested_ppi));
            }
            return;
        }
        let percent = (self.side_unit(side) == UnitKind::Percent && !self.relative).then_some(value);
        let pixels = if self.relative { original + pixels } else { pixels };
        if self.scale(side, pixels, percent) {
            self.remember(side, value, true);
        }
    }

    /// Keeps what was typed to show and report it back, unless `value` is outside the side's range: the size was then
    /// clamped, and the value no longer describes it.
    fn remember(&mut self, side: Side, value: f64, accepted: bool) {
        if !self.range(side).contains(&value) {
            return;
        }
        self.typed = Some(Typed {
            side,
            value,
            unit: self.side_unit(side),
            relative: self.relative,
            size: self.current,
            ppi: self.ppi,
            together: self.sides_scale_together(),
            constrained: self.resampling && self.sides_scale_together() && !self.multiple_sides_edited,
            accepted,
        });
    }

    /// Sets one side in pixels, scaling the other by the opening ratio when locked. Returns whether the other side
    /// came out as scaled: `false` when it was clamped to the limits, so the typed side no longer describes the size.
    /// Under a dialog's own limit ([`max_side`](Self::max_side)) a scaled side over it stops there and the typed side
    /// is worked back from it, so the proportions stay.
    ///
    /// A side typed as a `percent` makes the other that percentage of its opening size too, computed as a recorded
    /// percentage replays (opening size x percent / 100), not from the typed side's rounded pixels (PhotoCraft
    /// #24996). A pixel or length side scales the other from its whole pixels, as a recorded side does.
    fn scale(&mut self, side: Side, pixels: f64, percent: Option<f64>) -> bool {
        let (original_width, original_height) = (f64::from(self.original.width.max(1)), f64::from(self.original.height.max(1)));
        let together = self.sides_scale_together();
        let max_side = self.max_side;
        let percent = percent.filter(|_| (1.0..=max_side).contains(&pixels.round()));
        let other = |rounded: u32, from: f64, to: f64| percent.map_or(f64::from(rounded) * to / from, |percent| to * percent / 100.0);
        let scaled = match side {
            Side::Width => {
                self.current.width = clamp_pixels(pixels, max_side, self.current.width);
                let scaled = other(self.current.width, original_width, original_height);
                if together {
                    self.current.height = clamp_pixels(scaled, max_side, self.current.height);
                }
                scaled
            }
            Side::Height => {
                self.current.height = clamp_pixels(pixels, max_side, self.current.height);
                let scaled = other(self.current.height, original_height, original_width);
                if together {
                    self.current.width = clamp_pixels(scaled, max_side, self.current.width);
                }
                scaled
            }
        };
        if together && self.fits_linked && scaled.round() > max_side {
            let (typed_original, other_original) = match side {
                Side::Width => (original_width, original_height),
                Side::Height => (original_height, original_width),
            };
            let typed = clamp_pixels(max_side * typed_original / other_original, max_side, pixels_along(self.current, side) as u32);
            self.current = match side {
                Side::Width => PixelSize::new(typed, max_side as u32),
                Side::Height => PixelSize::new(max_side as u32, typed),
            };
        }
        !together || (1.0..=max_side).contains(&scaled.round())
    }
}
