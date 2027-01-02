//! `ThumbRow`: triangle thumbs on one row, each setting a value of its own, as the input and output rows of a levels
//! editor do. One leaf with a focusable thumb part per value. A press on a thumb grabs it and a drag moves it by the
//! pointer's travel; a press elsewhere on the row jumps the nearest thumb there; arrows, the wheel and AccessKit step
//! the focused thumb. Each value is mixed or not on its own. The row's rules (order, wrap, split halves) are
//! `RowRules`; what a press off the thumbs does is the row's [`OffThumbs`].
//!
//! Alt keeps the meaning it has in Photoshop's Blend If: on a split thumb it moves one half alone, at full rate on a
//! drag (from the moment it is held) and by the plain step on a key or the wheel; without it the pair moves together.
//! On a thumb that is not split, Alt scales a move finer as on every value control.

use super::track::{self, Pick, Press, Scale, SliderScale, ThumbRing, TrackFace, Travel, travel};
use super::words::ValueDragWords;
use crate::contract::{
    Access, Bind, BindMut, Common, Component, Cx, Edit as _, EditResponse, Focus as _, Input, MeasureCx, Numeric, Outcome, PaintUi, PartsCx,
    Pointer as _, Props, Remember as _, Role, Styled as _, WordSetCx as _,
};
use crate::primitives::{DataWidth, PaintShape, StrokeWidth, TextRun};
use crate::runtime::access::Name;
use crate::runtime::env::Label;
use crate::runtime::focus::{ActivateKeys, FocusShape, KeepKeys, KeyUse};
use crate::style::{ComponentStyle, DataColor, Flags, FocusLook, StyleColor, StyleCx, TextLook, TrackLook, grown};
use craft_behavior::nav::{LARGE_STEPS, StepResult, ValueAxes, ValueSteps, step_value};
use craft_behavior::part::PartRef;
use craft_behavior::{
    EditEvent, HitLevel, HitPriority, Metrics, Mixed, MoveMods, NavMove, PartKey, PressPhase, PressState, Sense, Wheel, wheel_step, wrap_value,
};
use craft_keymap::Mods;
use craft_theme::{Opacity, Rgba, Stateful, States};
use egui::{CornerRadius, Pos2, Rangef, Rect, Vec2, pos2};
use std::ops::RangeInclusive;

/// How far a thumb's width runs past the standard handle side, in small handle sides (the old levels thumb: 8 + 6 / 2).
const THUMB_WIDTH_IN_SMALL_HANDLES: f32 = 0.5;

#[cfg(feature = "suite")]
pub(crate) mod stories;

/// The row-wide part: a press off the thumbs lands here.
pub(crate) const ROW: PartKey = PartKey::new("row");

/// The style of a thumb row.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct ThumbRowStyle {
    /// The padding around the row, and the least size: a control high.
    #[style(metrics)]
    pub metrics: Metrics,
    /// The focus ring.
    #[style(focus)]
    pub focus: FocusLook,
    /// A thumb's fill when its `Thumb` gives no face.
    pub face: Stateful<StyleColor>,
    /// A thumb's edge.
    pub edge: Stateful<StyleColor>,
    /// The ring round a thumb while a press at the pointer would move it.
    pub ring: ThumbRing,
    /// How far from a thumb's centre a press grabs it.
    pub hit: f32,
    /// The width and height of a thumb's triangle.
    pub thumb: Vec2,
    /// The track a track face paints: only its `thickness` has an effect.
    pub track: TrackLook,
    /// The length a row asks for along its axis.
    pub length: f32,
    /// The ink of a [`SpanInk::Faint`] span.
    pub span_faint: StyleColor,
    /// The ink of a [`SpanInk::Muted`] span.
    pub span_muted: StyleColor,
    /// The thickness of a span.
    pub span: f32,
    /// The height of [`SpanFace::Blocks`].
    pub block: f32,
    /// The line a [`SpanFace::Blocks`] thumb draws: `stroke.medium`, `stroke.thick` under the pointer and pressed.
    pub block_line: Stateful<f32>,
    /// The caption in a span and the value beside a thumb: caption type in `text.muted`. The row grows with a span's
    /// caption, not with a value.
    #[style(text)]
    pub caption: TextLook,
    /// The fills of the [`SpanInk::Series`] spans, in order: the theme's `data.series`, part transparent.
    pub series: [DataColor; 8],
    /// Between a thumb and the value beside it: `space.gap.tight`.
    pub caption_gap: f32,
    /// The height of a thumb's triangle by the tokens.
    #[style(closed = "it is what `thumb` starts from, which tells a triangle an adjustment enlarged")]
    own_thumb: f32,
}

/// How a thumb's value is kept among the row's other values.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub enum Order {
    /// Anywhere in its range: it passes the other thumbs.
    Free,
    /// At least `gap` above the value of thumb `below` and below that of thumb `above`. A move stops there, or pushes
    /// the other thumb along, as the row's [`Neighbours`] say.
    #[non_exhaustive]
    Between {
        /// The thumb whose value this one stays above, if any.
        below: Option<usize>,
        /// The thumb whose value this one stays below, if any.
        above: Option<usize>,
        /// The least distance kept from each of them, in the row's values.
        gap: f64,
    },
}

impl Order {
    /// Between thumbs `below` and `above`, `gap` apart.
    pub const fn between(below: Option<usize>, above: Option<usize>, gap: f64) -> Self {
        Order::Between { below, above, gap }
    }
}

/// What a thumb does when a move takes it into a thumb it is ordered with ([`Order::Between`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum Neighbours {
    /// It stops there.
    #[default]
    Stop,
    /// It pushes the other thumb along, and that one the next, up to the end of the range: a Blend If bar's handles.
    Push,
}

/// What a press off the thumbs does: one beyond the reach of every thumb.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum OffThumbs {
    /// The nearest thumb jumps to the pointer, on a tap and on a drag: a levels row.
    #[default]
    Jump,
    /// A drag takes the nearest thumb to the pointer; a tap only focuses it: a Blend If bar.
    Nearest,
    /// Nothing: only a press on a thumb moves one. The range thumbs of a hue editor.
    Ignore,
}

/// The ink of a [`ThumbSpan`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum SpanInk {
    /// The theme's faint text colour.
    Faint,
    /// The theme's muted text colour.
    Muted,
    /// The span in `data.series[n]`, `n` from 0 to 7.
    Series(u8),
}

/// A band along the row from one thumb to another, under the thumbs' tips: the extent of a hue range and of its
/// full-strength part. In a wrapping row it runs forward from `from` round to `to`.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct ThumbSpan {
    /// Where the span starts.
    pub from: SpanEnd,
    /// Where the span ends.
    pub to: SpanEnd,
    /// Its ink.
    pub ink: SpanInk,
    /// A caption centred in the span, dropped when it does not fit.
    pub caption: Option<Label>,
}

/// How a row with spans draws them and its thumbs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum SpanFace {
    /// A thin band under the thumbs' tips, the thumbs triangles: a hue range.
    #[default]
    Strip,
    /// Blocks two controls tall that the thumbs split, each thumb a line across them with its value text at the top
    /// beside it: the bands of a multiband effect between its crossovers.
    Blocks,
}

/// An end of a [`ThumbSpan`]: a thumb, or an end of the row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum SpanEnd {
    /// The thumb at this index.
    Thumb(usize),
    /// The start of the row.
    Start,
    /// The end of the row.
    End,
}

impl ThumbSpan {
    /// A span from thumb `from` to thumb `to` in `ink`.
    pub const fn new(from: usize, to: usize, ink: SpanInk) -> Self {
        ThumbSpan { from: SpanEnd::Thumb(from), to: SpanEnd::Thumb(to), ink, caption: None }
    }

    /// A span between two ends, which may be the row's start or end, in `ink`.
    pub fn between(from: SpanEnd, to: SpanEnd, ink: SpanInk) -> Self {
        ThumbSpan { from, to, ink, caption: None }
    }

    /// Centres `caption` in the span, dropped when it does not fit.
    #[must_use]
    pub fn caption(mut self, caption: Label) -> Self {
        self.caption = Some(caption);
        self
    }
}

/// Where a thumb sits that a function of the row's values places (a levels gamma thumb, between the black and the
/// white one). Both functions get the row's values as drawn.
#[derive(Clone, Copy, Debug)]
#[non_exhaustive]
pub struct Follow {
    /// The row value the thumb sits at, for its own value.
    pub at: fn(&[f64], f64) -> f64,
    /// The thumb's own value that puts it at row value `x`, unsnapped.
    pub value_at: fn(&[f64], f64) -> f64,
}

impl Follow {
    /// A thumb placed by `at` and set from a row position by `value_at`.
    pub const fn new(at: fn(&[f64], f64) -> f64, value_at: fn(&[f64], f64) -> f64) -> Self {
        Follow { at, value_at }
    }
}

/// One thumb of a [`ThumbRow`].
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct Thumb {
    label: Label,
    face: Option<DataColor>,
    scale: Option<Scale>,
    follow: Option<Follow>,
    order: Order,
    unset: Option<f64>,
    reset: Option<f64>,
    falling: bool,
    split: bool,
    alt_reports: bool,
    locked: bool,
    opens: bool,
}

impl Thumb {
    /// The part key of a row's thumbs: thumb `i` is `Thumb::PART.at(i)`.
    pub const PART: PartKey = PartKey::new("thumb");

    /// A thumb named `label`, free among the others, with the row's range and step. The label is the accessible
    /// name, a whole phrase the app translates; the row's own label comes before it.
    pub fn new(label: impl Into<Label>) -> Self {
        Thumb {
            label: label.into(),
            face: None,
            scale: None,
            follow: None,
            order: Order::Free,
            unset: None,
            reset: None,
            falling: false,
            split: false,
            alt_reports: false,
            locked: false,
            opens: false,
        }
    }

    /// A double click or Enter on this thumb reports [`ThumbRowOutput::opened`] instead of the reset.
    #[must_use]
    pub fn opens(mut self) -> Self {
        self.opens = true;
        self
    }

    /// The triangle's fill, a colour from data; the theme's knob colour by default.
    #[must_use]
    pub fn face(mut self, face: DataColor) -> Self {
        self.face = Some(face);
        self
    }

    /// How the value is kept among the others.
    #[must_use]
    pub fn order(mut self, order: Order) -> Self {
        self.order = order;
        self
    }

    /// A value with its own `range` and `step`, which `follow` places on the row.
    #[must_use]
    pub fn follows(mut self, range: &RangeInclusive<f64>, step: f64, follow: Follow) -> Self {
        self.scale = Some(Scale::new(range, Some(step), SliderScale::Linear));
        self.follow = Some(follow);
        self
    }

    /// Where a mixed value, or one that is not a finite number, is drawn; the start of its range by default.
    #[must_use]
    pub fn unset_at(mut self, value: f64) -> Self {
        self.unset = Some(value);
        self
    }

    /// The value a reset of this thumb restores: Reset while it is focused and a double click on it set this thumb
    /// alone; a thumb without one resets the whole binding.
    #[must_use]
    pub fn reset(mut self, value: f64) -> Self {
        self.reset = Some(value);
        self
    }

    /// With `on`, the thumb shows a value set elsewhere (a parameter driven by an input or a function): it keeps its
    /// place and look, shows its value on hover, takes no press, key, focus or reset, and its node is read-only. A
    /// press near it moves the nearest thumb that is not locked.
    #[must_use]
    pub const fn locked(mut self, on: bool) -> Self {
        self.locked = on;
        self
    }

    /// The thumb is split into two halves and the next thumb of the row is its high half: this one is the low half,
    /// drawn as the left half of a triangle; the next one only brings its own face, range and order. The pair's
    /// values `[low, high]` sit in consecutive entries with `low <= high`.
    ///
    /// A drag, a key, the wheel and an AccessKit change of either half move the pair together, keeping the spread.
    /// While Alt is held a drag moves only the half it grabs, at full rate, and a key or the wheel moves the focused
    /// half alone by the plain step: Alt is not the fine scale on a split thumb. Where the halves coincide they draw
    /// as one triangle, and a press takes the half on its side of the tip. A row does not combine a split thumb with
    /// wrapping.
    ///
    /// Several split thumbs that are [`Order::Free`] pass each other. A press takes the one nearest the pointer; where
    /// two share a place, each draws on one side of the tip (two triangles: the first on the low side) and a press
    /// takes the one on its side.
    #[must_use]
    pub fn split(mut self) -> Self {
        self.split = true;
        self
    }

    /// Alt held on a drag of this thumb is reported in [`ThumbRowOutput::held`] and is not the fine scale: the thumb
    /// moves at full rate (a levels black or white point, where Alt shows the clipped pixels).
    #[must_use]
    pub fn alt_reports(mut self) -> Self {
        self.alt_reports = true;
        self
    }

    /// The value falls as the thumb moves toward the end (a levels gamma): arrows, Page keys, Home, End and the
    /// wheel still move the thumb the way they point.
    #[must_use]
    pub fn falling(mut self) -> Self {
        self.falling = true;
        self
    }
}

/// The order of a wrapping row's thumbs round the period.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct Anchor {
    /// The thumb the others are measured from; it is free to turn.
    pub first: usize,
    /// The most the last thumb may be past the first, in the row's values.
    pub max_span: f64,
}

impl Anchor {
    /// Thumbs keep their index order going round from thumb `first`, the last at most `max_span` past it. The span
    /// is positive and less than the range.
    pub const fn new(first: usize, max_span: f64) -> Self {
        Anchor { first, max_span }
    }
}

/// What a key, the wheel, a screen-reader request or a tap did to a thumb.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub enum ThumbOp {
    /// A move in the direction of the value: `Forward` and `Up` increase it.
    Move(NavMove, MoveMods),
    /// Sets the value.
    Set(f64),
    /// A wheel event: one notch is one step, Shift scales it larger and Alt finer. The flag is whether the row reads
    /// right to left.
    Wheel(Wheel, bool),
}

/// An operation on one thumb of a row.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct RowOp {
    /// The thumb's index in the row.
    pub thumb: usize,
    /// What happens to it.
    pub op: ThumbOp,
}

impl RowOp {
    /// `op` on thumb `thumb`.
    pub const fn new(thumb: usize, op: ThumbOp) -> Self {
        RowOp { thumb, op }
    }
}

/// What a row's values may be: each thumb's range and its order among the others. The row applies every key, wheel
/// and pointer change through these rules.
#[derive(Clone, Copy, Debug)]
#[non_exhaustive]
pub struct RowRules<'r, const N: usize> {
    thumbs: &'r [Thumb; N],
    scale: Scale,
    /// The period values wrap at.
    wrap: Option<f64>,
    anchored: Option<Anchor>,
    push: bool,
}

impl<const N: usize> RowRules<'_, N> {
    fn scale_of(&self, i: usize) -> Scale {
        self.thumbs[i].scale.unwrap_or(self.scale)
    }

    /// The other half of the split thumb that thumb `i` is a half of.
    fn partner(&self, i: usize) -> Option<usize> {
        if self.thumbs[i].split { Some(i + 1).filter(|j| *j < N) } else { i.checked_sub(1).filter(|j| self.thumbs[*j].split) }
    }

    /// Whether the row holds several split thumbs that pass each other: a Blend If bar's two sliders.
    fn free_pairs(&self) -> bool {
        self.wrap.is_none() && self.thumbs.iter().all(|t| t.order == Order::Free) && self.thumbs.iter().filter(|t| t.split).count() > 1
    }

    /// The half of a triangle each thumb draws with the thumbs at `values`; none is a whole one. A split pair draws two
    /// halves, or one triangle where they coincide. Where split thumbs pass each other, a triangle that another pair
    /// shares its place with keeps the side the other leaves free: of two triangles, the first pair takes the low side.
    /// Two halves of different pairs on one side of one place likewise part: the later pair's half moves to the free
    /// side.
    fn halves(&self, values: &[f64; N]) -> [Option<Half>; N] {
        let own: [Option<Half>; N] = std::array::from_fn(|i| match self.partner(i) {
            Some(j) if values[i] != values[j] => Some(if j > i { Half::Low } else { Half::High }),
            _ => None,
        });
        if !self.free_pairs() {
            return own;
        }
        std::array::from_fn(|i| {
            if let Some(half) = own[i] {
                // A half of another pair at the same place on the same side: the later pair's half takes the other.
                let clash = (0..i).any(|k| values[k] == values[i] && own[k] == Some(half) && self.partner(i) != Some(k));
                return Some(match (clash, half) {
                    (false, half) => half,
                    (true, Half::Low) => Half::High,
                    (true, Half::High) => Half::Low,
                });
            }
            let j = self.partner(i)?;
            let others = || (0..N).filter(move |&k| k != i && k != j && values[k] == values[i]);
            let taken = |half| others().any(|k| own[k] == Some(half));
            match (taken(Half::Low), taken(Half::High)) {
                (true, false) => Some(Half::High),
                (false, true) => Some(Half::Low),
                (false, false) => others().find(|&k| self.partner(k).is_some()).map(|k| if k > i { Half::Low } else { Half::High }),
                (true, true) => None,
            }
        })
    }

    /// `value` in a wrapping row: from the start of `scale`, less than a period on.
    fn wrapped(&self, scale: &Scale, value: f64) -> f64 {
        self.wrap.map_or(value, |period| wrap_value(value, scale.min, period))
    }

    /// `delta` as the short way round a wrapping row, in `-period / 2..=period / 2`.
    fn short(&self, delta: f64) -> f64 {
        self.wrap.map_or(delta, |period| delta - period * (delta / period).round())
    }

    /// The values as drawn: each in its range, and one that is mixed or not finite where its thumb says.
    pub fn placed(&self, value: &[Mixed<f64>; N]) -> [f64; N] {
        std::array::from_fn(|i| {
            let scale = self.scale_of(i);
            let place = |v: f64| if self.wrap.is_some() { self.wrapped(&scale, v) } else { scale.place(v) };
            match value[i].same() {
                Some(&v) if v.is_finite() => place(v),
                _ => self.thumbs[i].unset.map_or(scale.min, place),
            }
        })
    }

    /// Where thumb `i` may go among the thumbs it is ordered with, which are at `values`. In a wrapping row the
    /// bounds are measured the short way round from the thumb's own value, and open where it has no neighbour.
    fn order_bounds(&self, values: &[f64; N], i: usize) -> (f64, f64) {
        self.order_bounds_besides(values, i, None)
    }

    /// [`order_bounds`](Self::order_bounds), with thumb `except` not counted: it moves with thumb `i`.
    fn order_bounds_besides(&self, values: &[f64; N], i: usize, except: Option<usize>) -> (f64, f64) {
        if let Some(anchor) = self.anchored {
            return self.anchored_bounds(values, i, anchor);
        }
        let scale = self.scale_of(i);
        let open = if self.wrap.is_some() { (f64::NEG_INFINITY, f64::INFINITY) } else { (scale.min, scale.max) };
        if self.push && self.wrap.is_none() {
            let (lowest, highest) = self.push_room(values, i);
            return (lowest[i], highest[i]);
        }
        let Order::Between { below, above, gap } = self.thumbs[i].order else { return open };
        let side = |j: Option<usize>, gap: f64, end: f64| {
            j.filter(|j| Some(*j) != except).and_then(|j| values.get(j)).map_or(end, |v| {
                if self.wrap.is_some() { values[i] + self.short(v - values[i]) + gap } else { (v + gap).clamp(scale.min, scale.max) }
            })
        };
        let (lo, hi) = (side(below, gap, open.0), side(above, -gap, open.1));
        (lo.min(hi), hi)
    }

    /// The order the row keeps as pairs `(a, b, gap)`, thumb `a` at least `gap` below thumb `b`: each thumb's
    /// `Order::Between`, and each split thumb's low half below its high half.
    fn orders(&self) -> Vec<(usize, usize, f64)> {
        let mut orders = Vec::new();
        for (i, thumb) in self.thumbs.iter().enumerate() {
            if let Order::Between { below, above, gap } = thumb.order {
                orders.extend(below.filter(|k| *k < N).map(|k| (k, i, gap)));
                orders.extend(above.filter(|k| *k < N).map(|k| (i, k, gap)));
            }
            if thumb.split && i + 1 < N {
                orders.push((i, i + 1, 0.0));
            }
        }
        orders
    }

    /// The lowest and the highest value each thumb can take in a row that pushes: the range's ends, less the gaps of
    /// the thumbs it would push ahead of it. A locked thumb other than `moving` stays at its value in `values`, so it
    /// bounds the thumbs that would push it.
    fn push_room(&self, values: &[f64; N], moving: usize) -> ([f64; N], [f64; N]) {
        let fixed = |k: usize| self.thumbs[k].locked && k != moving;
        let mut lowest: [f64; N] = std::array::from_fn(|k| if fixed(k) { values[k] } else { self.scale_of(k).min });
        let mut highest: [f64; N] = std::array::from_fn(|k| if fixed(k) { values[k] } else { self.scale_of(k).max });
        let orders = self.orders();
        for _ in 0..N {
            for &(a, b, gap) in &orders {
                lowest[b] = lowest[b].max(lowest[a] + gap);
                highest[a] = highest[a].min(highest[b] - gap);
            }
        }
        (lowest, highest)
    }

    /// `to` with the thumbs a move of the thumbs in `moved` ran into pushed along, in the direction of the move, so
    /// every order holds again; `from` is where the moved thumbs were. A row that stops changes nothing.
    fn pushed(&self, from: &[f64; N], to: &mut [f64; N], moved: &[usize]) {
        if !self.push || self.wrap.is_some() {
            return;
        }
        let rising = moved.first().is_some_and(|&m| to[m] > from[m]);
        let orders = self.orders();
        for _ in 0..N * N {
            let mut changed = false;
            for &(a, b, gap) in &orders {
                if to[a] + gap <= to[b] {
                    continue;
                }
                // A locked thumb is never pushed: the bounds kept the move clear of it.
                let fixed = |k: usize| moved.contains(&k) || self.thumbs[k].locked;
                let (fixed_a, fixed_b) = (fixed(a), fixed(b));
                if fixed_a && fixed_b {
                    continue;
                }
                if fixed_a || (!fixed_b && rising) {
                    to[b] = self.scale_of(b).snap(to[a] + gap);
                } else {
                    to[a] = self.scale_of(a).snap(to[b] - gap);
                }
                changed = true;
            }
            if !changed {
                break;
            }
        }
    }

    /// `row` with the thumbs in `moved` set to `to`'s values and the thumbs they ran into pushed along; the others
    /// keep `row`'s values, mixed or not.
    fn with_moved(&self, row: &[Mixed<f64>; N], to: [f64; N], moved: &[usize]) -> [Mixed<f64>; N] {
        let from = self.placed(row);
        let mut to = to;
        self.pushed(&from, &mut to, moved);
        std::array::from_fn(|k| if moved.contains(&k) || to[k] != from[k] { Mixed::Same(to[k]) } else { row[k] })
    }

    /// How far past the first thumb each thumb is, going round from it in index order: the distance from the thumb
    /// before it, the short way on, and at most the span.
    fn offsets(&self, values: &[f64; N], anchor: Anchor, period: f64) -> [f64; N] {
        let mut offset = [0.0; N];
        let mut before = anchor.first;
        for k in 1..N {
            let j = (anchor.first + k) % N;
            offset[j] = (offset[before] + (values[j] - values[before]).rem_euclid(period)).min(anchor.max_span);
            before = j;
        }
        offset
    }

    /// Where thumb `i` may go in an anchored row, in values counted from the first thumb's: a thumb between its
    /// neighbours' places and, for the last, the span; the first thumb at most half a period before the next one
    /// and so that the last stays within the span.
    fn anchored_bounds(&self, values: &[f64; N], i: usize, anchor: Anchor) -> (f64, f64) {
        let Some(period) = self.wrap else { return (f64::NEG_INFINITY, f64::INFINITY) };
        let offset = self.offsets(values, anchor, period);
        let base = values[anchor.first];
        let at = |k: usize| offset[(anchor.first + k) % N];
        match (i + N - anchor.first) % N {
            0 if N == 1 => (f64::NEG_INFINITY, f64::INFINITY),
            0 => (base + (at(1) - period / 2.0).max(at(N - 1) - anchor.max_span), base + at(1)),
            k if k + 1 == N => (base + at(k - 1), base + anchor.max_span),
            k => (base + at(k - 1), base + at(k + 1)),
        }
    }

    /// `value` as thumb `i` is aimed at it: in an anchored row the first thumb goes the short way round, the others
    /// to where the value is, counted from the first thumb forward.
    fn aim(&self, values: &[f64; N], i: usize, value: f64) -> f64 {
        match (self.anchored, self.wrap) {
            (Some(anchor), Some(period)) if i != anchor.first => wrap_value(value, values[anchor.first], period),
            (Some(_), _) => values[i] + self.short(value - values[i]),
            _ => value,
        }
    }

    /// Where thumb `i` may go, with the others at `values`: among the thumbs it is ordered with, and a half of a
    /// split thumb between its partner and the end.
    fn bounds(&self, values: &[f64; N], i: usize) -> (f64, f64) {
        let (mut lo, mut hi) = self.order_bounds(values, i);
        // In a row that pushes, a half pushes its partner instead of stopping at it.
        match self.partner(i).filter(|_| !self.push) {
            Some(j) if j > i => {
                hi = hi.min(values[j]);
                lo = lo.min(hi);
            }
            Some(j) => {
                lo = lo.max(values[j]);
                hi = hi.max(lo);
            }
            None => {}
        }
        (lo, hi)
    }

    /// Where thumb `i` may go when its split partner `j` moves with it, keeping the spread: within its own bounds
    /// among the other thumbs while the partner stays within its own.
    fn pair_bounds(&self, values: &[f64; N], i: usize, j: usize) -> (f64, f64) {
        let (lo_i, hi_i) = self.order_bounds_besides(values, i, Some(j));
        let (lo_j, hi_j) = self.order_bounds_besides(values, j, Some(i));
        let hi = (hi_i - values[i]).min(hi_j - values[j]);
        let lo = (lo_i - values[i]).max(lo_j - values[j]).min(hi);
        (values[i] + lo, values[i] + hi)
    }

    /// The split partner a move of thumb `i` takes along: none when the thumb is not split or moves `alone`.
    fn taken_along(&self, i: usize, alone: bool) -> Option<usize> {
        // A locked partner is a stationary boundary, not taken along.
        self.partner(i).filter(|j| !alone && !self.thumbs[*j].locked)
    }

    /// Where a move of thumb `i` may take it: with its partner, if it takes one, or else alone among the others.
    fn move_bounds(&self, values: &[f64; N], i: usize, alone: bool) -> (f64, f64) {
        match self.taken_along(i, alone) {
            Some(j) => self.pair_bounds(values, i, j),
            None => self.bounds(values, i),
        }
    }

    /// `row`, whose values are drawn at `values`, with thumb `i` moved to `to_i`, a value settled within its
    /// [`move_bounds`](Self::move_bounds): a split half takes its partner along by the same amount unless it moves
    /// `alone`, and the thumbs they run into are pushed along.
    fn moved_to(&self, row: &[Mixed<f64>; N], values: &[f64; N], i: usize, to_i: f64, alone: bool) -> [Mixed<f64>; N] {
        let mut to = *values;
        to[i] = to_i;
        match self.taken_along(i, alone) {
            Some(j) => {
                to[j] = values[j] + (to[i] - values[i]);
                self.with_moved(row, to, &[i, j])
            }
            None => self.with_moved(row, to, &[i]),
        }
    }

    /// The bounds AccessKit reports for thumb `i`: the range of a wrapping row, else where a change of its value may
    /// take it (a split half with its partner).
    fn reported_bounds(&self, values: &[f64; N], i: usize) -> (f64, f64) {
        let scale = self.scale_of(i);
        if self.wrap.is_some() { (scale.min, scale.max) } else { self.move_bounds(values, i, false) }
    }

    /// `value` for thumb `i`: within `bounds` and on its stops; in a wrapping row, then wrapped.
    fn settle(&self, i: usize, value: f64, (lo, hi): (f64, f64)) -> f64 {
        let scale = self.scale_of(i);
        if self.wrap.is_none() {
            return scale.snap(value).clamp(lo, hi);
        }
        let wrap = |v: f64| self.wrapped(&scale, v);
        wrap(scale.snap(wrap(value.clamp(lo, hi))))
    }

    /// `row` with `op` applied to its thumb: from where the thumb is drawn (an unset or mixed thumb steps from where
    /// it sits), on its stops and within its bounds among the others, so the order and the gap hold. The thumb takes
    /// a number; the other thumbs keep `row`'s values, mixed or not. On a half of a split thumb the op moves the pair,
    /// keeping the spread; a move with the fine flag (Alt) or a wheel event with Alt moves the half alone, by the
    /// plain step.
    pub fn apply(&self, op: &RowOp, row: &[Mixed<f64>; N]) -> [Mixed<f64>; N] {
        let values = self.placed(row);
        let i = op.thumb;
        let (op, alone) = match (self.partner(i), op.op) {
            (None, op) => (op, false),
            (Some(_), ThumbOp::Move(mv, mods)) => (ThumbOp::Move(mv, mods.fine(false)), mods.fine),
            (Some(_), ThumbOp::Wheel(wheel, rtl)) => {
                let mut plain = wheel;
                plain.mods.alt = false;
                (ThumbOp::Wheel(plain, rtl), wheel.mods.alt)
            }
            (Some(_), op @ ThumbOp::Set(_)) => (op, false),
        };
        let bounds = self.move_bounds(&values, i, alone);
        let to = if self.wrap.is_some() { self.apply_wrapped(&op, &values, i, bounds) } else { self.apply_plain(&op, &values, i, bounds) };
        self.moved_to(row, &values, i, to, alone)
    }

    /// What `op` does to the step maths: a move or a wheel event gives the new value from `steps`.
    fn stepped(op: &ThumbOp, steps: &ValueSteps) -> StepResult {
        match op {
            ThumbOp::Move(mv, mods) => step_value(steps, ValueAxes::Both, *mv, *mods),
            ThumbOp::Wheel(wheel, rtl) => wheel_step(steps, ValueAxes::Both, wheel, *rtl),
            ThumbOp::Set(value) => StepResult::Set(*value),
        }
    }

    /// The value `op` gives thumb `i`, which may go within `bounds`. A key or the wheel moves it from between two stops to
    /// the next one in its direction first ([`Scale::settled`]).
    fn apply_plain(&self, op: &ThumbOp, values: &[f64; N], i: usize, bounds: (f64, f64)) -> f64 {
        let (scale, from) = (self.scale_of(i), values[i]);
        let small = scale.small();
        // Steps without an end, so the distance to a neighbour is not taken for a count of steps.
        let steps = ValueSteps::new(from, f64::NEG_INFINITY, f64::INFINITY, small, small * LARGE_STEPS);
        match Self::stepped(op, &steps) {
            StepResult::Set(next) if matches!(op, ThumbOp::Set(_)) => scale.snap(next).clamp(bounds.0, bounds.1),
            StepResult::Set(next) if scale.has_step() => scale.settled(from, next, bounds),
            StepResult::Set(next) => scale.place(next.clamp(bounds.0, bounds.1)),
            _ => from,
        }
    }

    /// [`apply_plain`](Self::apply_plain) for a wrapping row: a step goes on past the range's end and comes back at
    /// its start ([`Scale::stop_round`]), and stops at a neighbour. Home and End go to the neighbours, or the range's
    /// start and its end less a step where there are none.
    fn apply_wrapped(&self, op: &ThumbOp, values: &[f64; N], i: usize, bounds: (f64, f64)) -> f64 {
        let scale = self.scale_of(i);
        let from = if self.anchored.is_some() { self.aim(values, i, values[i]) } else { values[i] };
        let target = match op {
            ThumbOp::Set(value) => self.aim(values, i, *value),
            ThumbOp::Move(NavMove::Start, _) if bounds.0.is_finite() => bounds.0,
            ThumbOp::Move(NavMove::Start, _) => scale.min,
            ThumbOp::Move(NavMove::End, _) if bounds.1.is_finite() => bounds.1,
            ThumbOp::Move(NavMove::End, _) => scale.max - scale.small(),
            ThumbOp::Move(..) | ThumbOp::Wheel(..) => {
                let small = scale.small();
                let steps = ValueSteps::new(0.0, f64::MIN, f64::MAX, small, small * LARGE_STEPS);
                let StepResult::Set(delta) = Self::stepped(op, &steps) else { return values[i] };
                let from = from.clamp(bounds.0, bounds.1);
                let start = self.wrapped(&scale, from);
                let stop = scale.stop_round(start, delta, self.wrap.unwrap_or(scale.span()));
                let target = from + (stop - start);
                let at = |value: f64| self.wrapped(&scale, value);
                // A neighbour stops the thumb where it is itself, also between two stops, as in a row that does not wrap.
                return if target < bounds.0 || target > bounds.1 { at(target.clamp(bounds.0, bounds.1)) } else { at(scale.snap(at(stop))) };
            }
        };
        self.settle(i, target, bounds)
    }
}

/// The thumbs on the row's track, in the row's pixels.
struct Layout<'r, const N: usize> {
    rules: RowRules<'r, N>,
    left: f32,
    right: f32,
    rtl: bool,
    /// Which thumb a press at a point moves.
    pick: Pick,
    /// The press moves only the half of a split thumb it grabs.
    alone: bool,
    off: OffThumbs,
    /// A thumb's drawn width.
    width: f32,
}

impl<'r, const N: usize> Layout<'r, N> {
    fn new(rules: RowRules<'r, N>, rect: Rect, thumb: Vec2, rtl: bool, reach: f32, alone: bool, off: OffThumbs) -> Self {
        let travel = travel(rect, thumb.x);
        let (left, right) = (travel.min, travel.max);
        // A wrapping row's period in points; 0 when the row does not wrap.
        let period = match rules.wrap {
            Some(period) if rules.scale.span() > 0.0 => ((right - left) as f64 * period / rules.scale.span()) as f32,
            _ => 0.0,
        };
        Layout { rules, left, right, rtl, pick: Pick { reach, overlap: thumb.x, period, span: false }, alone, off, width: thumb.x }
    }

    fn x_of(&self, value: f64) -> f32 {
        let fraction = self.rules.scale.position(value) as f32;
        self.left + (self.right - self.left) * if self.rtl { 1.0 - fraction } else { fraction }
    }

    /// The row value thumb `i` sits at.
    fn at(&self, values: &[f64; N], i: usize) -> f64 {
        self.rules.thumbs[i].follow.map_or(values[i], |f| (f.at)(values, values[i]))
    }

    fn xs(&self, values: &[f64; N]) -> [f32; N] {
        std::array::from_fn(|i| self.x_of(self.at(values, i)))
    }

    /// What a press at `x` moves, with the thumbs at `values`: none off the thumbs in a row that ignores such a
    /// press.
    fn press(&self, values: &[f64; N], x: f32) -> Option<Press> {
        let xs = self.xs(values);
        // A locked thumb keeps its place but no press picks it: the pick runs over the unlocked thumbs, and its
        // indices map back to row indices before anything else reads them.
        let unlocked: Vec<usize> = (0..N).filter(|&i| !self.rules.thumbs[i].locked).collect();
        let unlocked = self.slider_under(values, &xs, unlocked, x);
        let open: Vec<f32> = unlocked.iter().map(|&i| xs[i]).collect();
        let picked = match self.pick.press(&open, x)? {
            Press::Grab(i) => Press::Grab(unlocked[i]),
            Press::Jump(i) => Press::Jump(unlocked[i]),
            Press::Either { first, last } => Press::Either { first: unlocked[first], last: unlocked[last] },
            Press::Span => Press::Span,
        };
        // The half on the press's side of a split pair's tip, unless that half is locked.
        let press = match self.side_of_tip(picked, &xs, x) {
            Press::Grab(i) | Press::Jump(i) if self.rules.thumbs[i].locked => picked,
            tipped => tipped,
        };
        match (press, self.off) {
            (Press::Jump(_), OffThumbs::Ignore) => None,
            _ => Some(press),
        }
    }

    /// Of the thumbs in `open`, those a press at `x` chooses among. Where split thumbs pass each other they are the two
    /// halves of one of them: the thumb drawn under the pointer, or when none or several are, the one nearest the
    /// pointer, and of thumbs at one place the one drawn on the pointer's side of the tip. Other rows choose among all
    /// of `open`.
    fn slider_under(&self, values: &[f64; N], xs: &[f32; N], open: Vec<usize>, x: f32) -> Vec<usize> {
        if !self.rules.free_pairs() {
            return open;
        }
        let halves = self.rules.halves(values);
        let under: Vec<usize> = open
            .iter()
            .copied()
            .filter(|&i| {
                let (left, right) = span(xs[i], self.width, halves[i], self.rtl);
                (left..=right).contains(&x)
            })
            .collect();
        if let [only] = under[..] {
            let partner = self.rules.partner(only);
            return open.into_iter().filter(|&i| i == only || Some(i) == partner).collect();
        }
        let among = if under.is_empty() { &open } else { &under };
        let Some(nearest) = among.iter().copied().min_by(|&a, &b| (x - xs[a]).abs().total_cmp(&(x - xs[b]).abs())) else { return open };
        let low_side = if self.rtl { x > xs[nearest] } else { x <= xs[nearest] };
        let side = if low_side { Half::Low } else { Half::High };
        let mut drawn = open.iter().copied().filter(|&i| xs[i] == xs[nearest] && halves[i].is_none_or(|half| half == side));
        // The last is painted on top.
        let top = drawn.next_back().unwrap_or(nearest);
        let partner = self.rules.partner(top);
        open.into_iter().filter(|&i| i == top || Some(i) == partner).collect()
    }

    /// `press` on a split thumb whose halves coincide, drawn as one triangle at `xs`, as a press on the half on the
    /// side of the tip where `x` is: the low half toward the lower values. Other presses are as they are.
    fn side_of_tip(&self, press: Press, xs: &[f32; N], x: f32) -> Press {
        let pair = match press {
            Press::Either { first, last } => Some((first, last)),
            Press::Grab(i) | Press::Jump(i) => self.rules.partner(i).map(|j| (i.min(j), i.max(j))),
            Press::Span => None,
        };
        let Some((low, high)) = pair.filter(|&(low, high)| self.rules.partner(low) == Some(high) && xs[low] == xs[high]) else {
            return press;
        };
        let toward_low = if self.rtl { x > xs[low] } else { x <= xs[low] };
        let half = if toward_low { low } else { high };
        if let Press::Jump(_) = press { Press::Jump(half) } else { Press::Grab(half) }
    }

    /// The pieces of `span` along the row, as x ranges: between its thumbs, and in a wrapping row forward from the
    /// first round to the second, in two pieces when that passes the end of the range.
    fn span_xs(&self, values: &[f64; N], span: &ThumbSpan) -> Vec<(f32, f32)> {
        let scale = &self.rules.scale;
        let end = |end| match end {
            SpanEnd::Thumb(i) if i < N => Some(self.at(values, i)),
            SpanEnd::Thumb(_) => None,
            SpanEnd::Start => Some(scale.min),
            SpanEnd::End => Some(scale.max),
        };
        let (Some(a), Some(b)) = (end(span.from), end(span.to)) else { return Vec::new() };
        let pieces = if self.rules.wrap.is_some() && b < a { vec![(a, scale.max), (scale.min, b)] } else { vec![(a.min(b), a.max(b))] };
        pieces
            .into_iter()
            .map(|(lo, hi)| {
                let (x, y) = (self.x_of(lo), self.x_of(hi));
                (x.min(y), x.max(y))
            })
            .collect()
    }

    /// The values with `press` dragged to the position `state` holds: the moved thumb from where it was at `anchor`
    /// (the values the gesture began from), the others as they were, mixed or not. A grabbed thumb moves by the
    /// pointer's travel and stays while the pointer is still; a jumping one goes to the pointer. The moved value
    /// snaps to its step and stays in its bounds among the others. A half of a split thumb takes its partner along,
    /// keeping the spread, unless the press moves it alone. `click` is a release that was not a drag: Alt does not
    /// scale it.
    fn moved(&self, anchor: &[Mixed<f64>; N], press: Press, state: &PressState, click: bool) -> [Mixed<f64>; N] {
        let out = *anchor;
        let Some((origin, pos)) = track::pointer(state) else { return out };
        let Some(i) = press.thumb(origin.x, pos.x) else { return out };
        if press.grabs() && pos.x == origin.x {
            return out;
        }
        let rules = &self.rules;
        let from = rules.placed(anchor);
        let placed_at = if rules.anchored.is_some() { rules.aim(&from, i, self.at(&from, i)) } else { self.at(&from, i) };
        let nonlinear = rules.wrap.is_none() && rules.scale.kind() != SliderScale::Linear;
        let units = if nonlinear { 0.0..=1.0 } else { rules.scale.min..=rules.scale.max };
        let travel = Travel { track: self.left..self.right, units, rtl: self.rtl, axis: craft_behavior::Axis::X };
        // Alt moves one half of a split thumb alone: that drag is not scaled finer.
        let fine = !click && !rules.thumbs[i].alt_reports && !(self.alone && rules.partner(i).is_some());
        let origin = if nonlinear { rules.scale.position(placed_at) } else { placed_at };
        let Some(at) = travel.value(press, origin, state, fine) else { return out };
        let at = if nonlinear { rules.scale.at_position(at) } else { at };
        let value = rules.thumbs[i].follow.map_or(at, |f| (f.value_at)(&from, at));
        // A jump in a wrapping row goes the short way round, in an anchored row forward from the first thumb.
        let value = if press.grabs() || rules.wrap.is_none() {
            value
        } else if rules.anchored.is_some() {
            rules.aim(&from, i, value)
        } else {
            from[i] + rules.short(value - from[i])
        };
        let to = rules.settle(i, value, rules.move_bounds(&from, i, self.alone));
        rules.moved_to(anchor, &from, i, to, self.alone)
    }
}

/// A half of a split thumb, drawn as the half of a triangle on its side of the tip's vertical.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Half {
    Low,
    High,
}

/// The horizontal extent of a thumb centred on `x` with `width`, or of one `half` of it. The low half lies toward the
/// lower values: on the left in a left-to-right row and on the right in a right-to-left one.
fn span(x: f32, width: f32, half: Option<Half>, rtl: bool) -> (f32, f32) {
    let (left, right) = (x - width / 2.0, x + width / 2.0);
    match (half, rtl) {
        (None, _) => (left, right),
        (Some(Half::Low), false) | (Some(Half::High), true) => (left, x),
        (Some(Half::High), false) | (Some(Half::Low), true) => (x, right),
    }
}

/// The triangle, tip up at `tip`, or one `half` of it.
fn triangle(tip: Pos2, size: Vec2, half: Option<Half>, rtl: bool) -> Vec<Pos2> {
    let (left, right) = span(tip.x, size.x, half, rtl);
    vec![tip, pos2(right, tip.y + size.y), pos2(left, tip.y + size.y)]
}

/// The values of the running drag when it began and the press it resolved to.
#[derive(Clone, Default)]
struct Held {
    anchor: Vec<Mixed<f64>>,
    press: Option<Press>,
    /// The thumb the pointer moves now, and the modifiers held in the latest pass of the drag.
    thumb: Option<usize>,
    mods: Mods,
}

/// The thumb a running drag moves and the modifiers held on it.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct ThumbHold {
    /// The thumb's index in the row.
    pub thumb: usize,
    /// The modifiers held in this pass.
    pub mods: Mods,
}

/// What a [`ThumbRow`] reports: the edit, and the thumb being dragged.
#[derive(Debug)]
#[non_exhaustive]
pub struct ThumbRowOutput<const N: usize> {
    /// The row's edit.
    pub edit: EditResponse<[Mixed<f64>; N]>,
    /// Each moved thumb's own part of the row's edit, in order: the thumb's index and its event, in the row's
    /// gesture. A span drag names every thumb; the whole-row events stay in `edit`.
    pub thumb_events: Vec<(usize, EditEvent<f64>)>,
    /// The drag in progress: its thumb and the modifiers held, so an editor can show what Alt means on a thumb that
    /// asked for [`Thumb::alt_reports`]. `None` when no drag runs.
    pub held: Option<ThumbHold>,
    /// The horizontal span the thumbs' centres travel along: the row's rect inset by half a thumb on each side. A
    /// thumb sits at one end of it at the range minimum and at the other at the maximum (the right end under a
    /// right-to-left flow). An editor places a plot or bar over it so the thumbs line up with what they edit.
    pub travel: Rangef,
    /// Where each thumb's centre sits horizontally, as the row draws it: a following thumb where its function places
    /// it, mirrored under a right-to-left flow. An editor lines up what it prints per thumb with these.
    pub xs: [f32; N],
    /// The index of the `opens` thumb a double click or Enter opened this pass; `None` otherwise.
    pub opened: Option<usize>,
}

impl<const N: usize> Outcome for ThumbRowOutput<N> {
    type Value = [Mixed<f64>; N];

    fn response(&self) -> &egui::Response {
        &self.edit.response
    }

    #[cfg(feature = "testing")]
    fn story_facts(&self) -> crate::testing::StoryOutput {
        self.edit.story_facts()
    }
}

/// The direction of the thumb when the value falls toward the end of the row.
fn against(mv: NavMove) -> NavMove {
    match mv {
        NavMove::Forward => NavMove::Back,
        NavMove::Back => NavMove::Forward,
        NavMove::Up => NavMove::Down,
        NavMove::Down => NavMove::Up,
        NavMove::PageUp => NavMove::PageDown,
        NavMove::PageDown => NavMove::PageUp,
        NavMove::Start => NavMove::End,
        NavMove::End => NavMove::Start,
        other => other,
    }
}

/// Thumbs on one row, tip up, each a value of its own. The row spans the width its flow offers, so it lines up with
/// the bars it marks positions on.
#[derive(crate::contract::Component, crate::contract::Props)]
#[component(probe(ThumbRow<'static, 4>))]
pub struct ThumbRow<'a, const N: usize> {
    #[common]
    common: Common,
    value: Bind<'a, [Mixed<f64>; N]>,
    range: RangeInclusive<f64>,
    /// The thumbs, one per value; unnamed free thumbs by default.
    #[prop]
    thumbs: [Thumb; N],
    /// The change of one arrow press; the default is a hundredth of the range.
    #[prop(quantity = "step")]
    step: Option<f64>,
    /// Values wrap at the length of the range (a hue bar): a thumb dragged or stepped past the end appears at the
    /// start. Distances between thumbs are measured the short way round.
    #[prop(flag)]
    wrap: bool,
    /// Thumbs keep their index order going round the period from one anchor thumb; implies `wrap`. An `Order` on a
    /// thumb of an anchored row has no meaning and stays `Free`.
    #[prop]
    anchor: Option<Anchor>,
    /// What a thumb does when a move takes it into a thumb it is ordered with: stop (the default) or push it along.
    #[prop]
    neighbours: Neighbours,
    /// What a press off the thumbs does: the nearest thumb jumps there (the default), only takes a drag, or nothing.
    #[prop]
    off_thumbs: OffThumbs,
    /// Bands along the row between thumbs, under their tips; none by default.
    #[prop]
    spans: &'a [ThumbSpan],
    /// How the spans and thumbs draw: a strip under triangles (the default) or blocks split by lines.
    #[prop]
    span_face: SpanFace,
    /// The row's track mapping (`Log` for frequencies); steps stay linear. A wrapping row uses `Linear`.
    #[prop]
    scale: SliderScale,
    /// Each thumb's value in the caller's words beside its tip, and as its AccessKit value text.
    #[prop]
    value_texts: Option<[Label; N]>,
    /// The groove above the thumbs ([`ThumbRow::track_face`]).
    track_face: Option<TrackFace<'a>>,
    /// The `opens` thumb this pass's double click or Enter opened, for [`ThumbRowOutput::opened`].
    opened: Option<usize>,
    /// The press, key or value step behind this pass's edit: the thumbs `thumb_events` names.
    pressed: Option<Press>,
}

/// The values of a row whose binding is mixed as a whole: every part is mixed.
fn all_mixed<const N: usize>() -> [Mixed<f64>; N] {
    std::array::from_fn(|_| Mixed::Mixed)
}

/// The part of `rect` the thumbs use: all of it, less the groove of a track face above them and the `drop` of their tips.
fn band(rect: Rect, groove: Option<f32>, drop: f32) -> Rect {
    Rect::from_min_max(pos2(rect.left(), rect.top() + groove.unwrap_or(0.0) + drop), rect.max)
}

impl ThumbRowStyle {
    /// The room over the thumbs for their tips where an adjustment makes the triangles higher, else 0, at any display scale: a
    /// component that gives the row a height of its own adds it to `thumb`. `split` tells whether a thumb of the row is split.
    pub fn tip_room(&self, split: bool) -> f32 {
        self.tip_drop(split, 1.0)
    }

    /// How much lower the tips stand where an adjustment makes the triangles higher, else 0. A triangle's edge fades out over
    /// a pixel, which reaches further past a finer tip; that of `split` halves is the finest.
    fn tip_drop(&self, split: bool, pixels_per_point: f32) -> f32 {
        if self.thumb.y <= self.own_thumb {
            return 0.0;
        }
        let half = self.thumb.x / 2.0;
        let reach = |height: f32| {
            let whole = half.atan2(height);
            let halved = if split { whole / 2.0 } else { whole };
            0.5 / pixels_per_point / halved.sin()
        };
        (reach(self.thumb.y) - reach(self.own_thumb)).max(0.0)
    }
}

/// The accessible name of a thumb: the row's label, then the thumb's own.
fn named(row: &str, thumb: String) -> Name {
    match (row.is_empty(), thumb.is_empty()) {
        (true, _) => Name::Text(thumb),
        (false, true) => Name::Text(row.to_owned()),
        (false, false) => Name::Joined(vec![row.to_owned(), thumb]),
    }
}

impl<'a, const N: usize> ThumbRow<'a, N> {
    /// A row editing `value` over `range`.
    pub fn new(value: Bind<'a, [Mixed<f64>; N]>, range: RangeInclusive<f64>) -> Self {
        ThumbRow {
            common: Common::new(),
            value,
            range,
            thumbs: std::array::from_fn(|_| Thumb::new("")),
            step: None,
            wrap: false,
            anchor: None,
            neighbours: Neighbours::Stop,
            off_thumbs: OffThumbs::Jump,
            spans: &[],
            span_face: SpanFace::Strip,
            scale: SliderScale::Linear,
            value_texts: None,
            track_face: None,
            opened: None,
            pressed: None,
        }
    }

    /// Paints a groove above the thumbs with `face`, a component shown as the look of the track (a colour gradient);
    /// the thumbs point up at it. A face paints left to right in either direction, so the row keeps its axis's
    /// left-to-right order under a right-to-left interface ([`Props::ltr_axis`]) and each thumb stays under the colour
    /// of its value.
    #[must_use]
    pub fn track_face(mut self, face: TrackFace<'a>) -> Self {
        self.track_face = Some(face);
        self.ltr_axis()
    }

    fn tip_drop(&self, style: &ThumbRowStyle, pixels_per_point: f32) -> f32 {
        style.tip_drop(self.thumbs.iter().any(|thumb| thumb.split), pixels_per_point)
    }

    /// What the values of this row may be.
    pub fn rules(&self) -> RowRules<'_, N> {
        let wrapping = self.wrap || self.anchor.is_some();
        debug_assert!(!wrapping || self.scale == SliderScale::Linear, "a wrapping row uses a linear scale");
        let scale = Scale::new(&self.range, self.step, if wrapping { SliderScale::Linear } else { self.scale });
        let wrap = (self.wrap || self.anchor.is_some()).then_some(scale.span()).filter(|period| *period > 0.0);
        let anchored = self.anchor.filter(|a| wrap.is_some() && a.first < N);
        RowRules { thumbs: &self.thumbs, scale, wrap, anchored, push: self.neighbours == Neighbours::Push }
    }
}

impl<const N: usize> Component for ThumbRow<'_, N> {
    const ROLE: Role = Role::GROUP;
    const OVERLAYS: bool = false;
    const KEYS: KeyUse = KeyUse::of(Input::Pointer).with_keep(KeepKeys::BlockArrows).with_activate(ActivateKeys::Neither);
    type Style = ThumbRowStyle;
    type Output = ThumbRowOutput<N>;

    fn style(cx: &StyleCx<'_>, _: ThumbRowStyleKey<N>) -> ThumbRowStyle {
        let control = cx.control();
        let (colors, handle) = (&cx.tokens.color, &cx.tokens.size.handle);
        let fixed = |rest: Rgba, disabled: Rgba| {
            Stateful::new(cx.color(rest)).off(States::new(cx.color(rest), cx.color(rest), cx.color(rest), cx.color(disabled)))
        };
        ThumbRowStyle {
            metrics: Metrics::new().min_size(Vec2::new(0.0, control.height)),
            focus: cx.focus_look(),
            face: fixed(colors.surface.knob, colors.state.disabled_fill),
            edge: fixed(colors.text.muted, colors.text.disabled),
            ring: ThumbRing::new(cx),
            hit: cx.tokens.size.hit.target,
            thumb: Vec2::new(handle.md + handle.sm * THUMB_WIDTH_IN_SMALL_HANDLES, handle.md),
            track: TrackLook { thickness: cx.tokens.size.ramp.bar, ..cx.track() },
            length: cx.tokens.size.length.track,
            span_faint: cx.color(colors.text.faint),
            span_muted: cx.color(colors.text.muted),
            span: cx.tokens.size.ramp.groove,
            block: control.height * 2.0,
            block_line: {
                let (medium, thick) = (cx.tokens.stroke.medium, cx.tokens.stroke.thick);
                Stateful::new(medium).off(States::new(medium, thick, thick, medium))
            },
            caption: track::mark_text(cx),
            series: colors.data.series.map(|color| DataColor::new(egui::Color32::from(craft_theme::Srgba::from(color.faded(Opacity::SPAN))))),
            caption_gap: cx.tokens.space.gap.tight,
            own_thumb: handle.md,
        }
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        let groove = if self.track_face.is_some() { cx.style.track.thickness } else { 0.0 };
        let caption_height = self
            .spans
            .iter()
            .filter_map(|span| span.caption.as_ref())
            .map(|caption| {
                let text = cx.env.resolve(caption);
                cx.layout(&TextRun::new(text.as_str()).look(&cx.style.caption)).size().y
            })
            .fold(0.0_f32, f32::max);
        let size = &cx.tokens.size;
        let drop = self.tip_drop(cx.style, cx.ui.ctx().pixels_per_point());
        let parts = (grown(cx.style.thumb.y, cx.style.own_thumb) + drop).max(grown(cx.style.span, size.ramp.groove));
        let row = if self.value_texts.is_some() {
            crate::display::row_for(cx.icon(), &cx.style.caption, track::MARK_TEXT, &cx.tokens.typography)
        } else {
            cx.icon()
        };
        let height = row.max(caption_height).max(parts);
        let height = if self.span_face == SpanFace::Blocks { height.max(cx.style.block) } else { height };
        Vec2::new(cx.style.length, height + groove)
    }

    fn fills(&self) -> Option<craft_behavior::Axis> {
        Some(craft_behavior::Axis::X)
    }

    /// The vertical wheel only while focused or armed (`Sense::WHEEL_Y_FOCUSED`), which no scope frees, since a wheel
    /// over the track has no one thumb to step: it steps the focused one.
    fn sense(&self) -> Sense {
        Sense::WHEEL_Y_FOCUSED
    }

    fn parts(&mut self, _: Rect, cx: &mut PartsCx<'_, Self>) {
        let rect = cx.content_rect;
        let rules = self.rules();
        debug_assert!(
            rules.anchored.is_none() || rules.thumbs.iter().all(|t| t.order == Order::Free),
            "an anchored row orders its thumbs itself; their `Order` stays `Free`"
        );
        debug_assert!(
            rules.thumbs.iter().enumerate().all(|(i, t)| !t.split || (i + 1 < N && !rules.thumbs[i + 1].split && rules.wrap.is_none())),
            "a split thumb needs a high half after it, which is not split itself, in a row that does not wrap"
        );
        let row = cx.value().cloned().unwrap_or_else(all_mixed);
        let shown = rules.placed(&row);
        let size = cx.style.thumb;
        let layout = Layout::new(rules, rect, size, cx.flow.is_rtl(), 0.0, false, self.off_thumbs);
        let xs = layout.xs(&shown);
        let groove = self.track_face.is_some().then_some(cx.style.track.thickness);
        let thumbs = band(rect, groove, self.tip_drop(cx.style, cx.ui.ctx().pixels_per_point()));
        let top = thumbs.top();
        let halves = rules.halves(&shown);
        if let Some(thickness) = groove {
            // The groove spans the thumbs' travel, so the end thumbs' tips sit on its ends.
            let span = travel(rect, cx.style.thumb.x);
            cx.part(track::GROOVE, Rect::from_x_y_ranges(span, rect.min.y..=rect.min.y + thickness));
        }
        cx.part(ROW, rect).sense(Sense::CLICK | Sense::DRAG).value_part().pointer_only("the arrow keys step the focused thumb");
        for i in 0..N {
            let (left, right) = span(xs[i], size.x, halves[i], cx.flow.is_rtl());
            // A blocks thumb is its split line, the row's height tall.
            let height = if self.span_face == SpanFace::Blocks { (rect.bottom() - top).max(size.y) } else { size.y };
            let thumb = Rect::from_min_size(pos2(left, top), Vec2::new(right - left, height));
            if rules.thumbs[i].locked {
                // Driven from elsewhere: the thumb takes no press and no focus, tells its value on hover, and its node
                // is read-only. The style has no read-only look, so it draws as an unlocked thumb.
                let text = rules.scale_of(i).text(&cx.env.units(), shown[i]);
                cx.part(Thumb::PART.at(i as u64), thumb)
                    .sense(Sense::HOVER)
                    .priority(HitPriority::new(HitLevel::Handle, 0))
                    .flags(Flags::READ_ONLY)
                    .tooltip(text);
                continue;
            }
            let part = cx
                .part(Thumb::PART.at(i as u64), thumb)
                .sense(Sense::DRAG)
                .priority(HitPriority::new(HitLevel::Handle, 0))
                .focusable()
                .focus_shape(FocusShape::Rect)
                .value_part();
            // An `opens` thumb takes its own double click even with no default: the pipeline would otherwise reset the
            // whole row.
            let part = if rules.thumbs[i].reset.is_some() || rules.thumbs[i].opens { part.own_reset() } else { part };
            // Enter opens an `opens` thumb; on any other thumb it stays for the host (a dialog's default button).
            if rules.thumbs[i].opens {
                part.activates(ActivateKeys::Enter);
            }
        }
    }

    fn bind(&mut self) -> Option<BindMut<'_, [Mixed<f64>; N]>> {
        Some(self.value.reborrow())
    }

    /// A host that keeps the row in `f32` writes proposals back rounded to it: elementwise, that
    /// is the gesture's own value, not a change under it (Slider's rule).
    fn same_value(&self, proposed: &[Mixed<f64>; N], host: &[Mixed<f64>; N]) -> bool {
        proposed.iter().zip(host.iter()).all(|(p, h)| match (p, h) {
            (Mixed::Same(a), Mixed::Same(b)) => {
                (a.is_nan() && b.is_nan()) || *a == *b || (a.is_finite() && b.is_finite() && craft_behavior::same_in_f32(*a, *b))
            }
            _ => p == h,
        })
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        // `rules` borrows `self`, so the press is collected here and stored once the rules are done.
        let mut pressed = self.pressed;
        let rules = self.rules();
        let (rect, rtl, reach, off) = (cx.content_rect, cx.flow.is_rtl(), cx.style.hit, self.off_thumbs);
        let size = cx.style.thumb;
        let row = cx.value().cloned().unwrap_or_else(all_mixed);
        let parts: Vec<PartRef> = std::iter::once(PartRef::from(ROW)).chain((0..N).map(|i| Thumb::PART.at(i as u64))).collect();
        for part in parts {
            let press = cx.part(part).press;
            match press.phase {
                PressPhase::DragStart { start, pos, .. } => {
                    // Alt moves a half of a split thumb alone while it is held, from the values the drag began at.
                    let layout = Layout::new(rules, rect, size, rtl, reach, press.mods.alt, off);
                    if let Some(picked) = layout.press(&rules.placed(&row), start.origin.x) {
                        let thumb = picked.thumb(start.origin.x, pos.x);
                        pressed = Some(thumb.map_or(picked, Press::Grab));
                        *cx.memory::<Held>() = Held { anchor: row.to_vec(), press: Some(picked), thumb, mods: press.mods };
                        if let Some(thumb) = thumb {
                            cx.focus_part(Thumb::PART.at(thumb as u64));
                        }
                        cx.begin();
                        cx.propose(layout.moved(&row, picked, &press, false));
                    }
                }
                PressPhase::Drag { start, pos, .. } => {
                    let held = cx.memory::<Held>().clone();
                    if let Some(picked) = held.press {
                        pressed = Some(picked.thumb(start.origin.x, pos.x).map_or(picked, Press::Grab));
                        let now = cx.memory::<Held>();
                        now.thumb = picked.thumb(start.origin.x, pos.x);
                        now.mods = press.mods;
                    }
                    if let (Some(picked), Ok(anchor)) = (held.press, <[Mixed<f64>; N]>::try_from(held.anchor)) {
                        let layout = Layout::new(rules, rect, size, rtl, reach, press.mods.alt, off);
                        cx.propose(layout.moved(&anchor, picked, &press, false));
                    }
                }
                PressPhase::Release { start, click, .. } => {
                    if cx.gesture().is_some() {
                        let held = cx.memory::<Held>().clone();
                        pressed = held.thumb.map(Press::Grab).or(held.press);
                        if let (Some(picked), Ok(anchor)) = (held.press, <[Mixed<f64>; N]>::try_from(held.anchor)) {
                            let layout = Layout::new(rules, rect, size, rtl, reach, press.mods.alt, off);
                            cx.propose(layout.moved(&anchor, picked, &press, false));
                        }
                        cx.commit();
                    } else if click && cx.part_presses(part) < 2 {
                        // A tap off the thumbs focuses the nearest one and, in a row whose thumbs jump, moves it there;
                        // a tap on a thumb moves none. A second click is the reset, which the pipeline applies.
                        let layout = Layout::new(rules, rect, size, rtl, reach, false, off);
                        if let Some(picked @ Press::Jump(thumb)) = layout.press(&rules.placed(&row), start.origin.x) {
                            pressed = Some(picked);
                            if off == OffThumbs::Jump
                                && let Some(&target) = layout.moved(&row, picked, &press, true)[thumb].same()
                            {
                                cx.set(rules.apply(&RowOp::new(thumb, ThumbOp::Set(target)), &row));
                            }
                            cx.focus_part(Thumb::PART.at(thumb as u64));
                        }
                    }
                }
                PressPhase::Cancel { .. } => {
                    let held = cx.memory::<Held>();
                    pressed = held.thumb.map(Press::Grab).or(held.press);
                }
                _ => {}
            }
        }
        let current = |cx: &Cx<'_, Self>| cx.value().cloned().unwrap_or_else(all_mixed);
        // Kept apart from `self` while `rules` borrows it; stored on each way out.
        let mut opened = None;
        if let Some(part) = cx.reset_part().filter(|part| part.key == Thumb::PART)
            && let Some(thumb) = part.index.map(|i| i as usize).filter(|i| *i < N && !rules.thumbs[*i].locked)
        {
            // The pipeline hands a double click and the Reset key alike to an `own_reset` part; on an `opens` thumb
            // the double click opens instead, told apart by the part's own press.
            if rules.thumbs[thumb].opens && cx.part(part).press.double_pressed() {
                opened = Some(thumb);
            } else if let Some(value) = rules.thumbs[thumb].reset {
                cx.set(rules.apply(&RowOp::new(thumb, ThumbOp::Set(value)), &current(&*cx)));
                pressed = Some(Press::Grab(thumb));
            }
        }
        // A running drag is one edit: keys, the wheel and SetValue wait for it.
        let running = cx.gesture().is_some();
        for thumb in 0..N {
            if let Some(next) = cx.intents().take_set_value_at(Thumb::PART.at(thumb as u64)).filter(|_| !running && !rules.thumbs[thumb].locked) {
                cx.set(rules.apply(&RowOp::new(thumb, ThumbOp::Set(next)), &current(&*cx)));
                pressed = Some(Press::Grab(thumb));
            }
        }
        let focused = cx
            .active_part()
            .filter(|part| part.key == Thumb::PART)
            .and_then(|part| part.index)
            .map(|i| i as usize)
            .filter(|i| *i < N && !rules.thumbs[*i].locked);
        let Some(thumb) = focused else {
            self.opened = opened;
            self.pressed = pressed;
            return;
        };
        let falling = rules.thumbs[thumb].falling;
        let direction = |mv: NavMove| if falling { against(mv) } else { mv };
        while let Some((mv, mods)) = cx.intents().take_move() {
            if !running {
                cx.set(rules.apply(&RowOp::new(thumb, ThumbOp::Move(direction(mv), mods)), &current(&*cx)));
                pressed = Some(Press::Grab(thumb));
            }
        }
        let wheel = if running {
            let _ = cx.take_wheel();
            None
        } else {
            cx.take_value_wheel()
        };
        // A share without scroll (part of a notch, or a gesture's end) leaves the row, a mixed thumb included.
        if let Some(mut wheel) = wheel.filter(|wheel| wheel.scroll.x != 0.0 || wheel.scroll.y != 0.0) {
            // A falling thumb moves the way the wheel points, so its value goes the other way; the share keeps its
            // notches.
            if falling {
                wheel.scroll = -wheel.scroll;
            }
            cx.set(rules.apply(&RowOp::new(thumb, ThumbOp::Wheel(wheel, rtl)), &current(&*cx)));
            pressed = Some(Press::Grab(thumb));
        }
        // Enter reaches the row only on an `opens` thumb, whose part declares it; on any other thumb it stays for the
        // host. The pass has already turned its `Activate` intent into the keyed activation.
        if rules.thumbs[thumb].opens && !running && cx.activation().is_some_and(|activation| activation.by_key) {
            opened = Some(thumb);
        }
        self.opened = opened;
        self.pressed = pressed;
    }

    fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
        let rules = self.rules();
        let words = cx.words::<ValueDragWords>();
        let row = cx.value().cloned().unwrap_or_else(all_mixed);
        let shown = rules.placed(&row);
        let text = |thumb: &Thumb| cx.env.resolve(&thumb.label).as_str().to_owned();
        for i in 0..N {
            let (lo, hi) = rules.reported_bounds(&shown, i);
            let own = text(&rules.thumbs[i]);
            let name = match rules.partner(i) {
                Some(j) if j > i => words.thumb_low.fill(&[("name", own.as_str())]),
                Some(j) => words.thumb_high.fill(&[("name", text(&rules.thumbs[j]).as_str())]),
                None => own,
            };
            let step = rules.scale_of(i).small();
            let numeric = match row[i].same() {
                Some(value) if value.is_finite() => Numeric::new(shown[i], lo..=hi),
                _ => Numeric::empty(lo..=hi),
            };
            let node = access.node(Thumb::PART.at(i as u64), Role::SLIDER);
            node.name = named(cx.resolved.label, name);
            node.automation_key(&format!("thumb.{i}"));
            let numeric = numeric.step(step).wraps(rules.wrap.is_some());
            node.numeric = Some(match &self.value_texts {
                Some(texts) => numeric.text(cx.env.resolve(&texts[i]).as_str()),
                None => numeric,
            });
        }
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let rules = self.rules();
        let style = cx.style;
        if let Some(face) = &self.track_face {
            face.paint(ui);
        }
        let draw = ui.draw();
        let row = cx.value().cloned().unwrap_or_else(all_mixed);
        let shown = rules.placed(&row);
        let size = style.thumb;
        let layout = Layout::new(rules, cx.content_rect, size, cx.flow.is_rtl(), style.hit, false, self.off_thumbs);
        let xs = layout.xs(&shown);
        let running = cx.gesture().and_then(|_| cx.recall::<Held>().press);
        let hovered = std::iter::once(PartRef::from(ROW))
            .chain((0..N).map(|i| Thumb::PART.at(i as u64)))
            .find_map(|part| cx.hover_pos(part))
            .and_then(|at| layout.press(&shown, at.x));
        let groove = self.track_face.is_some().then_some(style.track.thickness);
        let thumbs = band(cx.content_rect, groove, self.tip_drop(style, cx.response.ctx.pixels_per_point()));
        let top = thumbs.top();
        let halves = rules.halves(&shown);
        let span_height = self
            .spans
            .iter()
            .filter_map(|span| span.caption.as_ref())
            .map(|caption| {
                let text = cx.env.resolve(caption);
                draw.layout(&TextRun::new(text.as_str()).look(&style.caption), f32::INFINITY).size().y
            })
            .fold(style.span, f32::max);
        let blocks = self.span_face == SpanFace::Blocks;
        let span_height = if blocks { (thumbs.bottom() - top).max(span_height) } else { span_height };
        for span in self.spans {
            for (left, right) in layout.span_xs(&shown, span) {
                let rect = Rect::from_x_y_ranges(left..=right, top..=top + span_height);
                let shape = PaintShape::Rect(rect, CornerRadius::ZERO);
                match span.ink {
                    SpanInk::Faint => draw.fill(&shape, style.span_faint),
                    SpanInk::Muted => draw.fill(&shape, style.span_muted),
                    SpanInk::Series(n) => {
                        if let Some(color) = style.series.get(n as usize) {
                            draw.data_fill(&shape, *color);
                        }
                    }
                }
                if let Some(caption) = &span.caption {
                    let text = cx.env.resolve(caption);
                    let run = TextRun::new(text.as_str()).look(&style.caption).color(cx.resolve(&style.caption.color));
                    let size = draw.layout(&run, f32::INFINITY).size();
                    if size.x <= rect.width() {
                        draw.text(Rect::from_center_size(rect.center(), size), &run);
                    }
                }
            }
        }
        for i in 0..N {
            // Coinciding halves are one triangle, which the low half draws.
            if rules.partner(i).is_some_and(|j| j < i && shown[i] == shown[j]) {
                continue;
            }
            let part = Thumb::PART.at(i as u64);
            let state = cx.core.part_state_lit(part, track::lit(running, hovered, i));
            if blocks {
                let line = PaintShape::Path(vec![pos2(xs[i], top), pos2(xs[i], thumbs.bottom())]);
                let width = DataWidth::points(state.resolve(&style.block_line));
                match rules.thumbs[i].face {
                    Some(face) => draw.stroke(&line, width, face),
                    None => draw.stroke(&line, width, state.resolve(&style.face)),
                }
                continue;
            }
            let points = triangle(pos2(xs[i], top), size, halves[i], cx.flow.is_rtl());
            style.ring.paint_pointer(&draw, &points, state.resolve(&style.ring.color));
            let shape = PaintShape::Polygon(points);
            match rules.thumbs[i].face {
                Some(face) => draw.data_fill(&shape, face),
                None => draw.fill(&shape, state.resolve(&style.face)),
            }
            draw.stroke(&shape, StrokeWidth::Thin, state.resolve(&style.edge));
        }
        if let Some(texts) = &self.value_texts {
            for i in 0..N {
                let text = cx.env.resolve(&texts[i]);
                let run = TextRun::new(text.as_str()).look(&style.caption).color(cx.resolve(&style.caption.color));
                let size = draw.layout(&run, f32::INFINITY).size();
                // beside a blocks thumb's line, beside a triangle's edge otherwise
                let half = if blocks { 0.0 } else { style.thumb.x / 2.0 };
                let after = xs[i] + half + style.caption_gap;
                let x = if after + size.x <= cx.content_rect.right() { after } else { xs[i] - half - style.caption_gap - size.x };
                let x = x.clamp(cx.content_rect.left(), (cx.content_rect.right() - size.x).max(cx.content_rect.left()));
                draw.text(Rect::from_min_size(pos2(x, top), size), &run);
            }
        }
    }

    fn finish(self, mut cx: Cx<'_, Self>) -> ThumbRowOutput<N> {
        let running = cx.gesture().is_some();
        let travel = travel(cx.content_rect, cx.style.thumb.x);
        let held = running.then(|| cx.memory::<Held>().clone()).and_then(|held| held.thumb.map(|thumb| ThumbHold { thumb, mods: held.mods }));
        let rules = self.rules();
        let row = cx.value().cloned().unwrap_or_else(all_mixed);
        let layout = Layout::new(rules, cx.content_rect, cx.style.thumb, cx.flow.is_rtl(), cx.style.hit, false, self.off_thumbs);
        let xs = layout.xs(&rules.placed(&row));
        let edit = cx.edit_response();
        let moved: Vec<usize> = self.pressed.map_or_else(Vec::new, |press| (0..N).filter(|&i| press.moves(i)).collect());
        let thumb_events = edit
            .events
            .iter()
            .flat_map(|event| moved.iter().filter_map(move |&thumb| thumb_event(event, thumb).map(|event| (thumb, event))))
            .collect();
        ThumbRowOutput { edit, thumb_events, held, travel, xs, opened: self.opened }
    }
}

/// Thumb `thumb`'s own part of the row's `event`: its value in the same gesture. `None` for a value event whose thumb
/// value is mixed.
fn thumb_event<const N: usize>(event: &EditEvent<[Mixed<f64>; N]>, thumb: usize) -> Option<EditEvent<f64>> {
    let part = |whole: &Mixed<[Mixed<f64>; N]>| match whole {
        Mixed::Same(parts) => parts[thumb],
        Mixed::Mixed => Mixed::Mixed,
    };
    let value = |parts: &[Mixed<f64>; N]| parts[thumb].same().copied();
    Some(match event {
        EditEvent::Begin { id, before, label, doc_key, .. } => EditEvent::begin(*id, part(before), label.clone(), *doc_key),
        EditEvent::Update { id, value: parts, .. } => EditEvent::update(*id, value(parts)?),
        EditEvent::Commit { id, before, after, .. } => EditEvent::commit(*id, part(before), value(after)?),
        EditEvent::Cancel { id, reason, before, .. } => EditEvent::cancel(*id, *reason, before.as_ref().map(part)),
        EditEvent::Set { before, after, label, doc_key, .. } => EditEvent::set(part(before), value(after)?, label.clone(), *doc_key),
        _ => return None,
    })
}
