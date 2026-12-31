//! A row's thumbnails: their size settings, targets, painters and the RowThumb component.

#[cfg(doc)]
use super::ListRow;
use crate::contract::{Common, Component, Cx, DisabledLook, PaintUi, Role};
use crate::list::words::ListWords;
use crate::primitives::ContentPainterCx;
use crate::runtime::env::Label;
use crate::style::{ComponentStyle, StyleCx};
use craft_behavior::{Metrics, Sense};
use egui::{Rect, Response};
use std::any::Any;
use std::sync::Arc;

/// The height the aspect's shape is measured at: only the proportion counts, so any finite positive height does.
const UNIT_HEIGHT: f32 = 1.0;

/// The width of a thumbnail as a multiple of its height.
#[derive(Clone, Copy, Debug, PartialEq, crate::contract::MemoProps, crate::contract::PlainData)]
pub struct ThumbAspect(f32);

impl ThumbAspect {
    /// Keeps a positive finite ratio, or uses a square for any other value.
    pub fn from_ratio(ratio: f32) -> Self {
        if ratio.is_finite() && ratio > 0.0 { Self(ratio) } else { Self::SQUARE }
    }

    /// As wide as high.
    pub const SQUARE: Self = Self(1.0);

    /// `wide` parts of width to `high` parts of height; a zero part counts as a vanishing one.
    pub fn new(wide: u16, high: u16) -> Self {
        Self((f32::from(wide) / f32::from(high.max(1))).max(f32::EPSILON))
    }

    /// The width as a multiple of the height.
    pub fn ratio(self) -> f32 {
        self.0
    }

    pub(crate) fn high(self, width: f32) -> f32 {
        width / self.0
    }

    pub(crate) fn of(self, height: f32) -> f32 {
        self.0 * height
    }

    /// The shape of a picture `width` by `height`; a square for a size that is not positive and finite.
    pub fn of_size(width: f32, height: f32) -> Self {
        // Both sides are checked: two negative sides would make a positive ratio.
        let side = |length: f32| length.is_finite() && length > 0.0;
        if side(width) && side(height) { Self::from_ratio(width / height) } else { Self::SQUARE }
    }

    /// The rect inside `cell` that shows a picture of this aspect whole, as large as fits and centred. A cell with no
    /// width or no height (or a negative one) leaves an empty rect at its centre. A cell open on one axis only (its
    /// span running from a finite edge to infinity in the right direction) is fitted by the other axis, anchored at the
    /// open axis's finite edge. Any other cell (open on both axes, NaN on either, or open the wrong way) has no size to
    /// fit and leaves an empty rect at its finite centre, else its finite edge, else the origin. No NaN or infinity
    /// ever comes out, even for a finite cell too large to measure.
    pub fn fit_in(self, cell: Rect) -> Rect {
        let (xs, ys) = ((cell.min.x, cell.max.x), (cell.min.y, cell.max.y));
        let empty = |at: egui::Pos2| Rect::from_min_max(at, at);
        let middle = egui::pos2(Self::middle(xs), Self::middle(ys));
        let ratio = self.of(UNIT_HEIGHT);
        let (width, height) = match (Axis::of(xs), Axis::of(ys)) {
            (Axis::Finite, Axis::Finite) => {
                let scale = ((xs.1 - xs.0) / ratio).min((ys.1 - ys.0) / UNIT_HEIGHT);
                (ratio * scale, UNIT_HEIGHT * scale)
            }
            (Axis::Finite, Axis::Open) => (xs.1 - xs.0, (xs.1 - xs.0) / ratio),
            (Axis::Open, Axis::Finite) => ((ys.1 - ys.0) * ratio, ys.1 - ys.0),
            _ => return empty(middle),
        };
        if !(width > 0.0 && height > 0.0 && width.is_finite() && height.is_finite()) {
            return empty(middle);
        }
        // A finite axis is centred; an open one starts at its finite edge, or ends there when it opens below.
        let start = |(lo, hi): (f32, f32), span: f32| match Axis::of((lo, hi)) {
            Axis::Finite => Self::middle((lo, hi)) - span / 2.0,
            _ if lo.is_finite() => lo,
            _ => hi - span,
        };
        let min = egui::pos2(start(xs, width), start(ys, height));
        let fitted = Rect::from_min_size(min, egui::Vec2::new(width, height));
        let sound = [fitted.min.x, fitted.min.y, fitted.max.x, fitted.max.y, fitted.width(), fitted.height(), fitted.center().x, fitted.center().y];
        if sound.iter().all(|v| v.is_finite()) { fitted } else { empty(middle) }
    }

    /// The middle of the span `(lo, hi)` without overflowing; a half-bounded span's finite end, an unbounded or NaN one's 0.
    fn middle((lo, hi): (f32, f32)) -> f32 {
        match (lo.is_finite(), hi.is_finite()) {
            (true, true) => lo / 2.0 + hi / 2.0,
            (true, false) => lo,
            (false, true) => hi,
            (false, false) => 0.0,
        }
    }
}

/// What a cell's span on one axis offers `fit_in`.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Axis {
    /// `lo < hi`, both finite.
    Finite,
    /// One end finite and the other infinite in the span's own direction: `-inf < hi` or `lo < +inf`.
    Open,
    /// Nothing to fit: NaN, zero, inverted, infinite at both ends or infinite the wrong way.
    Unusable,
}

impl Axis {
    fn of((lo, hi): (f32, f32)) -> Self {
        if lo.is_nan() || hi.is_nan() || lo >= hi {
            Self::Unusable
        } else if lo.is_finite() && hi.is_finite() {
            Self::Finite
        } else if lo.is_finite() != hi.is_finite() {
            Self::Open
        } else {
            Self::Unusable
        }
    }
}

/// The thumbnail setting of a list, which the host stores.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[non_exhaustive]
pub enum ThumbSize {
    /// No thumbnail: rows are one control high.
    #[default]
    None,
    /// `size.thumb.sm`.
    Small,
    /// `size.thumb.md`.
    Medium,
    /// `size.thumb.lg`.
    Large,
    /// A size the user enters: a list row is that many points high and its thumbnail is the row less the thumbnail
    /// padding; a picture or a tile of this size is that many points on a side.
    Custom(ThumbPoints),
}

impl ThumbSize {
    /// Every named setting a user picks from; [`ThumbSize::Custom`] is entered as a number instead.
    pub const ALL: [ThumbSize; 4] = [ThumbSize::None, ThumbSize::Small, ThumbSize::Medium, ThumbSize::Large];

    /// The side the setting takes from the small, medium and large sides; 0 for `None`, the entered points for
    /// `Custom`.
    pub(crate) const fn pick(self, sides: [f32; 3]) -> f32 {
        match self {
            ThumbSize::None => 0.0,
            ThumbSize::Small => sides[0],
            ThumbSize::Medium => sides[1],
            ThumbSize::Large => sides[2],
            ThumbSize::Custom(points) => points.length(),
        }
    }

    /// The setting's name in the language of `words`.
    pub fn label(self, words: &ListWords) -> Label {
        match self {
            ThumbSize::None => words.thumb_none.clone(),
            ThumbSize::Small => words.thumb_small.clone(),
            ThumbSize::Medium => words.thumb_medium.clone(),
            ThumbSize::Large => words.thumb_large.clone(),
            ThumbSize::Custom(_) => words.thumb_custom.clone(),
        }
    }
}

/// The size of [`ThumbSize::Custom`]: whole points from [`ThumbPoints::MIN`] to [`ThumbPoints::MAX`]. A value outside
/// that range is clamped into it, both by [`ThumbPoints::new`] and when a saved setting is read, so a row is never
/// drawn at a size outside it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize, serde::Deserialize)]
#[serde(from = "u16", into = "u16")]
pub struct ThumbPoints(u16);

impl ThumbPoints {
    /// The smallest size, in points.
    pub const MIN: u16 = 12;
    /// The largest size, in points.
    pub const MAX: u16 = 100;

    /// `points` whole points, clamped to `MIN..=MAX`.
    pub const fn new(points: u16) -> Self {
        Self(if points < Self::MIN {
            Self::MIN
        } else if points > Self::MAX {
            Self::MAX
        } else {
            points
        })
    }

    /// The size in whole points.
    pub const fn get(self) -> u16 {
        self.0
    }

    /// The size as a length in points.
    pub(crate) const fn length(self) -> f32 {
        self.0 as f32
    }
}

impl From<u16> for ThumbPoints {
    /// [`ThumbPoints::new`]: clamped to `MIN..=MAX`.
    fn from(points: u16) -> Self {
        Self::new(points)
    }
}

impl From<ThumbPoints> for u16 {
    fn from(points: ThumbPoints) -> Self {
        points.get()
    }
}

/// One of a row's thumbnails.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ThumbTarget {
    /// The first thumbnail ([`ListRow::thumb`]).
    First,
    /// A thumbnail after the first ([`ListRow::extra_thumb`]), counted from 0 in the order added.
    Extra(usize),
}

impl ThumbTarget {
    /// The thumbnail a part of a row names, as a collection reports the part under the pointer
    /// (`ContextMenuRequest::part`); `None` for any other part.
    pub fn of_part(part: craft_behavior::PartRef) -> Option<ThumbTarget> {
        let at = part.index.filter(|_| part.key == super::show::THUMB)?;
        usize::try_from(at).ok().map(target_at)
    }

    /// The row part this thumbnail is, the inverse of [`ThumbTarget::of_part`]: a thumbnail is a pointer-only part
    /// with no access node, so a test finds its place by this part.
    pub fn part(self) -> craft_behavior::PartRef {
        let at = match self {
            ThumbTarget::First => 0,
            ThumbTarget::Extra(i) => i + 1,
        };
        super::show::THUMB.at(at as u64)
    }
}

/// The thumbnails a row's editing is aimed at, framed with corner brackets: usually one, several when the edit goes to
/// them together (a frame and its content), where one set of brackets frames each run of adjacent targets. Built from
/// one [`ThumbTarget`] or an array of them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ThumbTargets(Vec<ThumbTarget>);

impl ThumbTargets {
    /// Whether `target` is one of them.
    pub fn contains(&self, target: ThumbTarget) -> bool {
        self.0.contains(&target)
    }
}

impl From<ThumbTarget> for ThumbTargets {
    fn from(target: ThumbTarget) -> Self {
        ThumbTargets(vec![target])
    }
}

impl<const N: usize> From<[ThumbTarget; N]> for ThumbTargets {
    fn from(targets: [ThumbTarget; N]) -> Self {
        ThumbTargets(targets.to_vec())
    }
}

/// How a row frames the thumbnails its editing is aimed at ([`ListRow::thumb_target`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ThumbTargetLook {
    /// Four corner brackets just outside the thumbnails.
    #[default]
    Brackets,
    /// A thin continuous line all round, a small gap outside the thumbnails' frame (a Layers panel's targeted layer).
    Ring,
}

/// Paints into a thumbnail's rect through the content painter, which is clipped to it.
pub type ThumbPaint<'a> = Box<dyn FnOnce(&ContentPainterCx, Rect) + 'a>;

/// Paints into a thumbnail's rect, given the ink of the row's icon; returns whether the row strokes its frame round the
/// thumbnail's slot.
pub(in crate::list) type InkedThumbPaint<'a> = Box<dyn FnOnce(&ContentPainterCx, Rect, crate::style::StyleColor) -> bool + 'a>;

/// A thumbnail after the first: its painter and the link glyph before it.
pub(in crate::list) struct Thumb<'a> {
    pub paint: Option<ThumbPaint<'a>>,
    /// The state of the link glyph before an extra thumbnail and its name, a whole pattern with `{row}`.
    pub link: Option<(bool, Label)>,
    /// The picture's own shape in a row of fitted thumbnails; `None` keeps the first thumbnail's.
    pub aspect: Option<ThumbAspect>,
}

/// The payload a thumbnail's drag session carries.
pub(super) type ThumbPayload = Arc<dyn Any + Send + Sync>;

/// The thumbnail at position `at` of the row's thumbnails: the first, then the extra ones.
pub(super) fn target_at(at: usize) -> ThumbTarget {
    if at == 0 { ThumbTarget::First } else { ThumbTarget::Extra(at - 1) }
}

/// The style of a thumbnail: it has no look of its own.
#[derive(Clone, Debug, Default, PartialEq, ComponentStyle)]
#[style(closed = "the row sets the picture's rect and draws its frame, and the app paints the picture")]
pub(crate) struct RowThumbStyle {
    #[style(metrics)]
    metrics: Metrics,
}

/// The picture of a row's thumbnail, painted by the host through the content painter, which is clipped to the
/// thumbnail's rect.
#[derive(crate::contract::Component)]
#[component(content_painter, sample = RowThumb::sample)]
pub(crate) struct RowThumb<'a> {
    #[common]
    common: Common,
    paint: Option<ThumbPaint<'a>>,
}

impl RowThumb<'static> {
    fn sample() -> Self {
        RowThumb::new(Box::new(|_, _| {}))
    }
}

impl<'a> RowThumb<'a> {
    pub(crate) fn new(paint: ThumbPaint<'a>) -> Self {
        RowThumb { common: Common::new(), paint: Some(paint) }
    }
}

impl Component for RowThumb<'_> {
    const ROLE: Role = Role::None;
    const PARTS: bool = false;
    const STOPS: bool = false;
    const OVERLAYS: bool = false;
    const DISABLED: DisabledLook = DisabledLook::Faded;
    type Style = RowThumbStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: RowThumbStyleKey) -> RowThumbStyle {
        RowThumbStyle::default()
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let painter = ui.content_painter(cx);
        if let Some(paint) = self.paint.take() {
            paint(&painter, cx.rect);
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}
