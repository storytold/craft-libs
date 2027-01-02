//! An audio level meter: a bar on a decibel scale with zone colors and a divider tick at each zone
//! boundary, an optional RMS mark and an optional peak-hold mark.
//!
//! The meter does not measure audio. The caller passes levels in dB relative to full scale (0 dB
//! is full scale), for example from its own peak and RMS detectors, and keeps a [`PeakHold`] per
//! channel when it wants a held peak. [`amplitude_to_db`] converts a linear peak. One call paints
//! one bar; a stereo meter is two calls.
//!
//! ```no_run
//! use craft_ui_widgets::meter::{LevelMeter, LevelMeterStyle, MeterOrientation, MeterScale, MeterZone, PeakHold, amplitude_to_db};
//! use craft_ui_widgets::contract::{Looks, Show as _};
//! use egui::{Color32, Stroke, Ui, vec2};
//!
//! let mut looks = Looks::new();
//! looks.style::<LevelMeter>(|_, _| {
//!     LevelMeterStyle::new(
//!         MeterZone::new(Color32::GREEN, Color32::DARK_GREEN),
//!         MeterZone::new(Color32::YELLOW, Color32::BROWN),
//!         MeterZone::new(Color32::RED, Color32::DARK_RED),
//!     )
//!     .scale(MeterScale::default())
//!     .boundaries(-18.0, -6.0)
//!     .rms(Stroke::new(1.0, Color32::WHITE))
//!     .hold(Stroke::new(1.0, Color32::LIGHT_GRAY))
//! });
//! // Pass `looks` to `InstallSpec::looks` before installing the runtime.
//! // One hold per channel, kept between frames: a 1.5 s hold, then a fall of 20 dB per second.
//! let mut holds = [PeakHold::new(1.5, 20.0), PeakHold::new(1.5, 20.0)];
//!
//! // Each frame, with the channels' linear peaks and the current time in seconds.
//! let mut frame = |ui: &mut Ui, peaks: [f32; 2], now: f64| {
//!     ui.horizontal(|ui| {
//!         for (name, (peak, hold)) in ["L", "R"].into_iter().zip(peaks.into_iter().zip(holds.iter_mut())) {
//!             let level = amplitude_to_db(peak);
//!             let mut meter =
//!                 LevelMeter::new(name, vec2(12.0, 120.0)).orientation(MeterOrientation::Vertical).level_db(level);
//!             if let Some(hold) = hold {
//!                 meter = meter.hold_db(hold.update(level, now));
//!             }
//!             meter.show(ui);
//!         }
//!     });
//! };
//! # let _ = &mut frame;
//! ```

use crate::contract::{Access, Common, Component, Cx, MeasureCx, Numeric, PaintUi, Props as _, Role, Sizing};
use crate::primitives::{DataWidth, PaintShape};
use crate::runtime::env::Label;
use crate::style::{ComponentStyle, DataColor, StyleCx};
use craft_behavior::{Axis, Input, Metrics, Sense};
use egui::{Color32, CornerRadius, Rect, Response, Stroke, Vec2, pos2};

/// The decibel range a meter shows, mapped linearly onto the bar.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MeterScale {
    floor_db: f32,
    ceiling_db: f32,
}

impl MeterScale {
    /// The widest range [`MeterScale::new`] accepts, in dB.
    pub const MAX_SPAN_DB: f32 = 200.0;

    /// A scale from `floor_db` (the empty bar) to `ceiling_db` (the full bar).
    ///
    /// Returns `None` when either value is not finite, when `floor_db` is not below `ceiling_db`,
    /// or when the range is wider than [`MeterScale::MAX_SPAN_DB`].
    pub fn new(floor_db: f32, ceiling_db: f32) -> Option<Self> {
        let valid = floor_db.is_finite() && ceiling_db.is_finite() && floor_db < ceiling_db && ceiling_db - floor_db <= Self::MAX_SPAN_DB;
        valid.then_some(Self { floor_db, ceiling_db })
    }

    /// The level at the empty end of the bar, in dB.
    pub fn floor_db(&self) -> f32 {
        self.floor_db
    }

    /// The level at the full end of the bar, in dB.
    pub fn ceiling_db(&self) -> f32 {
        self.ceiling_db
    }

    /// Where `db` falls on the bar, from 0 (at or below the floor) to 1 (at or above the ceiling).
    /// NaN and negative infinity give 0.
    pub fn position(&self, db: f32) -> f32 {
        if db.is_nan() {
            return 0.0;
        }
        ((db - self.floor_db) / (self.ceiling_db - self.floor_db)).clamp(0.0, 1.0)
    }

    /// `db` limited to the scale's range; NaN gives the floor.
    pub fn clamp(&self, db: f32) -> f32 {
        if db.is_nan() { self.floor_db } else { db.clamp(self.floor_db, self.ceiling_db) }
    }
}

impl Default for MeterScale {
    /// -60 dB to 0 dB.
    fn default() -> Self {
        Self { floor_db: -60.0, ceiling_db: 0.0 }
    }
}

/// A linear amplitude (1.0 is full scale) in dB: `20 * log10(|amplitude|)`.
///
/// Zero gives negative infinity and NaN gives NaN, which [`MeterScale::position`] draws as an
/// empty bar.
pub fn amplitude_to_db(amplitude: f32) -> f32 {
    20.0 * amplitude.abs().log10()
}

/// A level in dB as a linear amplitude: `10^(db / 20)`. Negative infinity gives 0.
pub fn db_to_amplitude(db: f32) -> f32 {
    10f32.powf(db / 20.0)
}

/// The lit and unlit colors of one zone of the bar.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct MeterZone {
    /// The part of the zone below the current level.
    pub lit: Color32,
    /// The part of the zone above the current level.
    pub unlit: Color32,
}

impl MeterZone {
    /// A zone with its lit and unlit colors.
    pub const fn new(lit: Color32, unlit: Color32) -> Self {
        Self { lit, unlit }
    }

    /// The color below the current level.
    pub fn lit(mut self, color: Color32) -> Self {
        self.lit = color;
        self
    }

    /// The color above the current level.
    pub fn unlit(mut self, color: Color32) -> Self {
        self.unlit = color;
        self
    }
}

/// Colors and zone boundaries for a [`LevelMeter`], taken from the application's theme.
///
/// The bar has three zones: `low` from the scale's floor to `mid_from_db`, `mid` up to
/// `high_from_db`, and `high` up to the ceiling. Boundaries outside the scale are limited to it,
/// and a `mid_from_db` above `high_from_db` is lowered to it. A muted channel is usually drawn
/// with a second style whose zones are gray.
#[derive(Clone, Copy, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct LevelMeterStyle {
    /// Padding around the bar and the least size. The gap has no effect.
    #[style(metrics)]
    pub metrics: Metrics,
    /// The decibel range the bar shows.
    pub scale: MeterScale,
    /// The zone from the floor to `mid_from_db`.
    pub low: MeterZone,
    /// The zone from `mid_from_db` to `high_from_db`.
    pub mid: MeterZone,
    /// The zone from `high_from_db` to the ceiling.
    pub high: MeterZone,
    /// The level, in dB, where the `mid` zone starts.
    pub mid_from_db: f32,
    /// The level, in dB, where the `high` zone starts.
    pub high_from_db: f32,
    /// The line across the bar at the RMS level; `Stroke::NONE` hides it.
    pub rms: Stroke,
    /// The line across the bar at the held peak; `Stroke::NONE` hides it.
    pub hold: Stroke,
    /// The outline color of RMS and held-peak markers and zone dividers; transparent hides the outline.
    pub marker_outline: Color32,
    /// Width of one edge in points. A style built without a theme keeps its one-pixel edge.
    outline_edge: Option<f32>,
    /// The tick across a third of the bar where the `mid` and `high` zones start, so the zones differ by more than color;
    /// `Stroke::NONE` hides it. A divider is left out where a zone next to it is shorter than twice its drawn width: the
    /// stroke's width, plus the outline's two edges when `marker_outline` is not transparent.
    pub divider: Stroke,
}

impl LevelMeterStyle {
    fn outline_width(&self, pixels_per_point: f32) -> f32 {
        if self.marker_outline == Color32::TRANSPARENT {
            return 0.0;
        }
        let edge = self.outline_edge.unwrap_or_else(|| pixels_per_point.recip());
        edge + edge
    }

    /// Three zones on the default scale, with boundaries at -18 and -6 dB and hidden marks.
    pub fn new(low: MeterZone, mid: MeterZone, high: MeterZone) -> Self {
        Self {
            metrics: Metrics::new(),
            scale: MeterScale::default(),
            low,
            mid,
            high,
            mid_from_db: -18.0,
            high_from_db: -6.0,
            rms: Stroke::NONE,
            hold: Stroke::NONE,
            marker_outline: Color32::TRANSPARENT,
            outline_edge: None,
            divider: Stroke::NONE,
        }
    }

    /// The range of the bar.
    pub fn scale(mut self, scale: MeterScale) -> Self {
        self.scale = scale;
        self
    }

    /// The starts of the middle and high zones, in dB.
    pub fn boundaries(mut self, mid_from_db: f32, high_from_db: f32) -> Self {
        self.mid_from_db = mid_from_db;
        self.high_from_db = high_from_db;
        self
    }

    /// The three zones, from the floor to the ceiling.
    pub fn zones(mut self, low: MeterZone, mid: MeterZone, high: MeterZone) -> Self {
        self.low = low;
        self.mid = mid;
        self.high = high;
        self
    }

    /// The RMS marker stroke.
    pub fn rms(mut self, stroke: Stroke) -> Self {
        self.rms = stroke;
        self
    }

    /// The held-peak marker stroke.
    pub fn hold(mut self, stroke: Stroke) -> Self {
        self.hold = stroke;
        self
    }

    /// The zone divider stroke.
    pub fn divider(mut self, stroke: Stroke) -> Self {
        self.divider = stroke;
        self
    }
}

/// Which way a [`LevelMeter`] fills.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum MeterOrientation {
    /// Fills from the left edge to the right.
    #[default]
    Horizontal,
    /// Fills from the bottom edge up.
    Vertical,
}

/// One bar of an audio level meter.
///
/// The surrounding UI scope supplies the ID. The meter takes no
/// clicks or keyboard focus. Screen readers get a meter whose name is `label`, whose value is the
/// level in dB limited to the scale, and whose minimum and maximum are the scale's floor and
/// ceiling. `value_text` adds a spoken value such as a translated "-12.0 dB".
/// Non-finite, non-positive or excessively large dimensions (over 4096 points) produce an
/// inert zero-size response without painting or registering an accessibility node, except when
/// the meter is the item a collection row shows, which takes the row's size.
#[derive(Clone, crate::contract::Component, crate::contract::Props)]
pub struct LevelMeter {
    #[common]
    common: Common,
    size: Vec2,
    /// The current level in dB; the bar is lit up to it.
    #[prop(quantity = "decibels")]
    level_db: f32,
    /// The RMS level in dB, drawn as a line with the style's `rms` stroke.
    #[prop(quantity = "decibels")]
    rms_db: Option<f32>,
    /// The held peak in dB, drawn as a line with the style's `hold` stroke.
    #[prop(quantity = "decibels")]
    hold_db: Option<f32>,
    /// Which way the bar fills; horizontal by default.
    #[prop]
    orientation: MeterOrientation,
    /// The value a screen reader speaks, for example "-12.0 dB" in the user's language.
    #[prop(into)]
    value_text: Option<String>,
}

impl LevelMeter {
    /// A meter showing silence until [`LevelMeter::level_db`] sets a level.
    pub fn new(label: impl Into<Label>, size: Vec2) -> Self {
        Self {
            common: Common::new(),
            size,
            level_db: f32::NEG_INFINITY,
            rms_db: None,
            hold_db: None,
            orientation: MeterOrientation::Horizontal,
            value_text: None,
        }
        .label(label)
        .sizing(Sizing::Content)
        .ltr_axis()
        .read_only(true)
    }

    fn valid_size(&self) -> bool {
        self.size.is_finite() && self.size.x > 0.0 && self.size.y > 0.0 && self.size.x <= 4096.0 && self.size.y <= 4096.0
    }
}

impl Component for LevelMeter {
    const ROLE: Role = Role::METER;
    const PARTS: bool = false;
    const STOPS: bool = false;
    const INPUT: Input = Input::Display;
    const SHOWS_LABEL: bool = false;
    const OVERLAYS: bool = false;
    type Style = LevelMeterStyle;
    type Output = Response;

    fn style(cx: &StyleCx<'_>, _: LevelMeterStyleKey) -> LevelMeterStyle {
        let colors = &cx.tokens.color;
        let zone = |lit, unlit| MeterZone::new(cx.color(lit).egui(), cx.color(unlit).egui());
        let mut style = LevelMeterStyle::new(
            zone(colors.status.good.text, colors.status.good.soft),
            zone(colors.status.warn.text, colors.status.warn.soft),
            zone(colors.status.bad.text, colors.status.bad.soft),
        )
        .rms(Stroke::new(cx.tokens.stroke.thin, cx.color(colors.text.normal).egui()))
        .hold(Stroke::new(cx.tokens.stroke.thin, cx.color(colors.text.normal).egui()))
        .divider(Stroke::new(cx.tokens.stroke.thin, cx.color(colors.text.normal).egui()));
        style.marker_outline = cx.color(colors.surface.background).egui();
        style.outline_edge = Some(cx.tokens.stroke.thin);
        style
    }

    fn measure(&mut self, _: &MeasureCx<'_, Self>) -> Vec2 {
        if self.valid_size() { self.size } else { Vec2::ZERO }
    }

    fn inert(&self) -> bool {
        !self.valid_size()
    }

    fn sense(&self) -> Sense {
        if self.valid_size() { Sense::HOVER } else { Sense::empty() }
    }

    fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
        let scale = cx.style.scale;
        let mut numeric = Numeric::new(accessible_value(&scale, self.level_db), f64::from(scale.floor_db())..=f64::from(scale.ceiling_db()));
        if let Some(text) = self.value_text.as_deref().filter(|text| !text.is_empty()) {
            numeric = numeric.text(text);
        }
        access.numeric(numeric).orientation(match self.orientation {
            MeterOrientation::Horizontal => Axis::X,
            MeterOrientation::Vertical => Axis::Y,
        });
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let rect = cx.content_rect;
        let scale = cx.style.scale;
        let draw = ui.draw();
        for (part, color) in segments(cx.style, rect, self.orientation, self.level_db) {
            if color != Color32::TRANSPARENT {
                draw.data_fill(&PaintShape::Rect(part, CornerRadius::ZERO), DataColor::new(color));
            }
        }
        let outline = cx.style.outline_width(cx.ctx.pixels_per_point());
        let divider = cx.style.divider;
        for line in dividers(cx.style, rect, self.orientation, cx.ctx.pixels_per_point()) {
            draw.clipped(rect, |draw| {
                if outline > 0.0 {
                    draw.stroke(
                        &PaintShape::Path(line.to_vec()),
                        DataWidth::points(divider.width + outline),
                        DataColor::new(cx.style.marker_outline),
                    );
                }
                draw.stroke(&PaintShape::Path(line.to_vec()), DataWidth::points(divider.width), DataColor::new(divider.color));
            });
        }
        for (db, stroke, middle) in [(self.hold_db, cx.style.hold, false), (self.rms_db, cx.style.rms, true)] {
            if let Some(db) = db
                && let Some(mut line) = inset_mark(&scale, rect, self.orientation, db, stroke.width, cx.ctx.pixels_per_point())
                && stroke.width.is_finite()
                && stroke.width > 0.0
            {
                if middle {
                    line = [line[0].lerp(line[1], 0.25), line[0].lerp(line[1], 0.75)];
                }
                draw.clipped(rect, |draw| {
                    if outline > 0.0 {
                        draw.stroke(
                            &PaintShape::Path(line.to_vec()),
                            DataWidth::points(stroke.width + outline),
                            DataColor::new(cx.style.marker_outline),
                        );
                    }
                    draw.stroke(&PaintShape::Path(line.to_vec()), DataWidth::points(stroke.width), DataColor::new(stroke.color));
                });
            }
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

/// A level rounded to 0.1 dB, so a screen reader is not sent a new value for every small change,
/// and kept within the scale when the floor or ceiling is not a whole tenth.
fn accessible_value(scale: &MeterScale, db: f32) -> f64 {
    let db = scale.clamp(db);
    if db == scale.floor_db() || db == scale.ceiling_db() {
        return f64::from(db);
    }
    let rounded = (f64::from(db) * 10.0).round() / 10.0;
    rounded.clamp(f64::from(scale.floor_db()), f64::from(scale.ceiling_db()))
}

/// The part of `rect` between bar positions `from` and `to` (0 to 1).
fn span(rect: Rect, orientation: MeterOrientation, from: f32, to: f32) -> Rect {
    match orientation {
        MeterOrientation::Horizontal => {
            Rect::from_min_max(pos2(rect.left() + rect.width() * from, rect.top()), pos2(rect.left() + rect.width() * to, rect.bottom()))
        }
        MeterOrientation::Vertical => {
            Rect::from_min_max(pos2(rect.left(), rect.bottom() - rect.height() * to), pos2(rect.right(), rect.bottom() - rect.height() * from))
        }
    }
}

/// The rectangles a meter at `level_db` fills, with their colors, in painting order.
#[doc(hidden)]
pub fn segments(style: &LevelMeterStyle, rect: Rect, orientation: MeterOrientation, level_db: f32) -> Vec<(Rect, Color32)> {
    let scale = style.scale;
    let high = scale.position(style.high_from_db);
    let mid = scale.position(style.mid_from_db).min(high);
    let lit = scale.position(level_db);
    let mut out = Vec::with_capacity(6);
    for (lo, hi, zone) in [(0.0, mid, style.low), (mid, high, style.mid), (high, 1.0, style.high)] {
        if hi <= lo {
            continue;
        }
        let top = lit.clamp(lo, hi);
        if top > lo {
            out.push((span(rect, orientation, lo, top), zone.lit));
        }
        if hi > top {
            out.push((span(rect, orientation, top, hi), zone.unlit));
        }
    }
    out
}

/// The share of the bar's cross axis a zone divider covers, from the top (horizontal) or left (vertical) edge. The held
/// peak crosses the whole bar and the RMS mark its middle half, so a mark on a divider still shows.
const DIVIDER_EXTENT: f32 = 1.0 / 3.0;

/// The ticks where the `mid` and `high` zones start, from the bar's top (horizontal) or left (vertical) edge across a
/// third of it. A divider is left out when the style hides it, when
/// it falls on the floor, the ceiling or the other divider, and when a zone next to it is shorter along the bar than
/// twice the divider's drawn width (stroke and outline), so a short bar keeps its level visible.
#[doc(hidden)]
pub fn dividers(style: &LevelMeterStyle, rect: Rect, orientation: MeterOrientation, pixels_per_point: f32) -> Vec<[egui::Pos2; 2]> {
    let stroke = style.divider;
    if !stroke.width.is_finite()
        || stroke.width <= 0.0
        || stroke.color == Color32::TRANSPARENT
        || !pixels_per_point.is_finite()
        || pixels_per_point <= 0.0
    {
        return Vec::new();
    }
    let drawn = stroke.width + style.outline_width(pixels_per_point);
    let length = match orientation {
        MeterOrientation::Horizontal => rect.width(),
        MeterOrientation::Vertical => rect.height(),
    };
    let scale = style.scale;
    let high = scale.position(style.high_from_db);
    let mid = scale.position(style.mid_from_db).min(high);
    let edges = [0.0, mid, high, 1.0];
    let mut out = Vec::with_capacity(2);
    for at in 1..=2 {
        let (below, here, above) = (edges[at - 1], edges[at], edges[at + 1]);
        let room = (here - below).min(above - here) * length;
        if room > 0.0 && room >= 2.0 * drawn {
            let line = span(rect, orientation, here, here);
            let [start, end] = match orientation {
                MeterOrientation::Horizontal => [line.center_top(), line.center_bottom()],
                MeterOrientation::Vertical => [line.left_center(), line.right_center()],
            };
            out.push([start, start.lerp(end, DIVIDER_EXTENT)]);
        }
    }
    out
}

/// The line across the bar at `db`, or `None` at or below the floor.
#[doc(hidden)]
pub fn mark(scale: &MeterScale, rect: Rect, orientation: MeterOrientation, db: f32) -> Option<[egui::Pos2; 2]> {
    let at = scale.position(db);
    if at <= 0.0 {
        return None;
    }
    let line = span(rect, orientation, at, at);
    Some(match orientation {
        MeterOrientation::Horizontal => [line.center_top(), line.center_bottom()],
        MeterOrientation::Vertical => [line.left_center(), line.right_center()],
    })
}

/// The marker center line, inset for the stroke width and pixel snapping.
#[doc(hidden)]
pub fn inset_mark(
    scale: &MeterScale,
    rect: Rect,
    orientation: MeterOrientation,
    db: f32,
    width: f32,
    pixels_per_point: f32,
) -> Option<[egui::Pos2; 2]> {
    if !width.is_finite() || width <= 0.0 || !pixels_per_point.is_finite() || pixels_per_point <= 0.0 {
        return None;
    }
    let mut line = mark(scale, rect, orientation, db)?;
    let length = match orientation {
        MeterOrientation::Horizontal => rect.width(),
        MeterOrientation::Vertical => rect.height(),
    };
    let inset = (width / 2.0 + 0.5 / pixels_per_point).min(length / 2.0);
    let mut inside = rect.shrink2(match orientation {
        MeterOrientation::Horizontal => Vec2::new(inset, 0.0),
        MeterOrientation::Vertical => Vec2::new(0.0, inset),
    });
    if inset >= length / 2.0 {
        match orientation {
            MeterOrientation::Horizontal => {
                inside.min.x = rect.center().x;
                inside.max.x = inside.min.x;
            }
            MeterOrientation::Vertical => {
                inside.min.y = rect.center().y;
                inside.max.y = inside.min.y;
            }
        }
    }
    if !rect.is_positive() {
        return None;
    }
    for point in &mut line {
        *point = inside.clamp(*point);
    }
    Some(line)
}

/// A held peak for one channel: it follows a rising level at once, stays for a hold time, then
/// falls at a fixed rate until it meets the level again.
///
/// Time comes from the caller in seconds (for example `ui.input(|i| i.time)`), so the hold does
/// not depend on the frame rate.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PeakHold {
    hold_secs: f64,
    fall_db_per_sec: f64,
    /// The loudest level since the hold last restarted, and when it arrived.
    caught_db: f32,
    caught_at: f64,
    /// The time of the last update.
    last_at: f64,
    /// The value the last update returned.
    held_db: f32,
}

impl PeakHold {
    /// The loudest level [`PeakHold::update`] holds, in dB. A louder level, positive infinity
    /// included, is held as this value, so the peak can still fall. It is just below
    /// `amplitude_to_db(f32::MAX)`.
    pub const MAX_LEVEL_DB: f32 = 770.0;

    /// A hold of `hold_secs` seconds followed by a fall of `fall_db_per_sec` dB per second.
    ///
    /// A hold of 0 lets the peak start falling at once, and a fall of 0 keeps the peak until
    /// [`PeakHold::reset`]. Returns `None` when either value is negative or not finite.
    pub fn new(hold_secs: f32, fall_db_per_sec: f32) -> Option<Self> {
        let valid = |v: f32| v.is_finite() && v >= 0.0;
        (valid(hold_secs) && valid(fall_db_per_sec)).then_some(Self {
            hold_secs: f64::from(hold_secs),
            fall_db_per_sec: f64::from(fall_db_per_sec),
            caught_db: f32::NEG_INFINITY,
            caught_at: 0.0,
            last_at: f64::NEG_INFINITY,
            held_db: f32::NEG_INFINITY,
        })
    }

    /// Take the level at time `now` (seconds) and return the held peak in dB.
    ///
    /// A NaN level counts as silence, and a level above [`PeakHold::MAX_LEVEL_DB`] counts as that
    /// value. A time that is not finite leaves the hold unchanged. A time earlier than the last
    /// update's keeps the peak from falling and restarts the hold time from `now`; a louder level
    /// is still taken at once, so the peak is never below the level.
    pub fn update(&mut self, level_db: f32, now: f64) -> f32 {
        if !now.is_finite() {
            return self.held_db;
        }
        let level = if level_db.is_nan() { f32::NEG_INFINITY } else { level_db.min(Self::MAX_LEVEL_DB) };
        if now < self.last_at {
            self.caught_db = self.held_db;
            self.caught_at = now;
        }
        self.last_at = now;
        let held = self.held_at(now);
        if level >= held {
            self.caught_db = level;
            self.caught_at = now;
            self.held_db = level;
        } else {
            self.held_db = held;
        }
        self.held_db
    }

    /// The held peak returned by the last [`PeakHold::update`]; negative infinity before the
    /// first one and after [`PeakHold::reset`].
    pub fn peak_db(&self) -> f32 {
        self.held_db
    }

    /// Forget the held peak, as after a change of source or a restart of the stream.
    pub fn reset(&mut self) {
        self.caught_db = f32::NEG_INFINITY;
        self.held_db = f32::NEG_INFINITY;
    }

    fn held_at(&self, now: f64) -> f32 {
        if self.fall_db_per_sec == 0.0 {
            return self.caught_db;
        }
        let falling = now - self.caught_at - self.hold_secs;
        if falling <= 0.0 || self.caught_db == f32::NEG_INFINITY {
            self.caught_db
        } else {
            (f64::from(self.caught_db) - falling * self.fall_db_per_sec) as f32
        }
    }
}

#[cfg(feature = "suite")]
pub(crate) mod stories {
    use super::{LevelMeter, MeterOrientation};
    use crate::contract::Show as _;
    use crate::testing::{Drive, StoryData, StoryOutput, story};
    use egui::{Ui, Vec2};

    /// The size of the horizontal story meter: a 120-point bar 12 points thick.
    const BAR: Vec2 = Vec2::new(120.0, 12.0);

    #[story(LevelMeter, covers = [Default], drive = Drive::Never)]
    fn level_meter(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
        LevelMeter::new("Audio level", BAR).level_db(-12.0).rms_db(-18.0).hold_db(-3.0).show(ui).into()
    }

    #[story(LevelMeter, covers = [], drive = Drive::Never)]
    fn vertical_level_meter(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
        LevelMeter::new("Audio level", Vec2::new(BAR.y, BAR.x)).orientation(MeterOrientation::Vertical).level_db(-12.0).hold_db(0.0).show(ui).into()
    }
}
