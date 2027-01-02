//! What `Slider`, `RangeSlider` and `ThumbRow` share: the scale that spreads a range over a track, the groove and fill,
//! marks, and the press resolver that says which thumb a press moves and how.

use crate::contract::{PaintUi, Show};
use crate::primitives::{DataWidth, Draw, PaintShape, StrokeWidth, TextRun};
use crate::runtime::env::Label;
use crate::style::{StyleColor, StyleCx, SurfaceEdge, SurfaceKind, SurfaceStyle, TextLook, TrackLook, TypeRole, UiTokens};
use crate::text::number::{grid_tolerance, round_to};
use craft_behavior::intent::{MoveMods, NavMove};
use craft_behavior::nav::{LARGE_STEPS, STEP_SHARE, StepResult, ValueAxes, ValueSteps, snap_to_step, step_value};
use craft_behavior::{Axis, Flow, PartKey, PartRef, PressPhase, PressState, ValueDrag, Wheel, wheel_step};
use craft_theme::{Contrast, KnobShape, Rgba, Stateful, States};
use egui::{CornerRadius, Pos2, Rangef, Rect, Stroke, Vec2};
use std::ops::{Range, RangeInclusive};

/// The part a track face paints as: the groove across the middle of the control.
pub(crate) const GROOVE: PartKey = PartKey::new("groove");

/// How wide a tab knob is, in its heights: the old Classic slider thumb, 10 by 16.
pub const TAB_WIDTH_IN_HEIGHTS: f32 = 0.625;

/// The size of a thumb on a value track along `axis`, from the theme's knob shape: a round knob is the control's glyph
/// across; a tab is the control's icon side long across the track and narrower than that along it, so a vertical
/// track's tab lies across it as a fader's cap does.
pub(crate) fn knob_size(cx: &StyleCx<'_>, axis: Axis) -> Vec2 {
    match cx.tokens.shape.knob {
        KnobShape::Round => Vec2::splat(cx.glyph()),
        KnobShape::Tab => tab_size(cx, axis),
    }
}

/// The size of a tab on a value track along `axis`: the control's icon side long across the track and narrower than
/// that along it.
pub(crate) fn tab_size(cx: &StyleCx<'_>, axis: Axis) -> Vec2 {
    let across = cx.control().icon;
    let along = across * TAB_WIDTH_IN_HEIGHTS;
    if axis == Axis::X { Vec2::new(along, across) } else { Vec2::new(across, along) }
}

/// The size of a mixing desk's cap on a value track along `axis`,
/// the control's icon side across the track and the control's height along it, so a hand finds it on a long track.
pub(crate) fn cap_size(cx: &StyleCx<'_>, axis: Axis) -> Vec2 {
    let control = cx.control();
    let (across, along) = (control.icon, control.height);
    if axis == Axis::X { Vec2::new(along, across) } else { Vec2::new(across, along) }
}

/// A slider's thumb of `shape`: a round knob is the knob's face rounded by the pill radius (round unless the theme
/// squares pills); a tab is a rectangular cap with the small radius, a control's face ringed in the knob's colour (the
/// centre line `paint_knob` draws across it takes that colour too), as a fader's cap. Disabled it lies flat, its face
/// moved toward the panel, as a switch's knob does; at high contrast it is hollow, as every thumb here is
/// ([`hollow_when_disabled`]).
pub(crate) fn knob(cx: &StyleCx<'_>, shape: KnobShape) -> Stateful<SurfaceStyle> {
    let knob = match shape {
        KnobShape::Round => SurfaceStyle { radius: UiTokens::corner(cx.tokens.shape.radius.pill), ..cx.surface(SurfaceKind::Knob) },
        KnobShape::Tab => SurfaceStyle {
            fill: cx.color(cx.tokens.color.surface.control).egui(),
            radius: UiTokens::corner(cx.tokens.shape.radius.sm),
            edge: SurfaceEdge::Border(Stroke::new(cx.tokens.stroke.thick, cx.color(cx.tokens.color.surface.knob).egui())),
            shadow: None,
        },
    };
    let colors = &cx.tokens.color;
    // A tab is drawn by its edge (its outline and centre line): disabled, that edge takes the disabled ink, so the cap
    // still shows where the value stands.
    let edge = match shape {
        KnobShape::Round => colors.line.divider,
        KnobShape::Tab => colors.text.disabled,
    };
    Stateful::new(knob).off(States::new(knob, knob, knob, cx.disabled_surface(&knob, edge)))
}

/// The disabled face of a thumb: `disabled` as it is, and hollow at high contrast ([`StyleCx::disabled_surface`]), where
/// a dimmed solid thumb is taken for an enabled one.
fn hollow_when_disabled(cx: &StyleCx<'_>, disabled: SurfaceStyle) -> SurfaceStyle {
    if cx.contrast() == Contrast::High { cx.disabled_surface(&disabled, cx.tokens.color.text.disabled) } else { disabled }
}

/// The thickness of `track`'s groove, `faced` by a gradient ramp or plain, where an adjustment made it larger
/// ([`crate::style::grown`]).
pub(crate) fn grown_groove(tokens: &UiTokens, track: &TrackLook, faced: bool) -> f32 {
    if faced { crate::style::grown(track.ramp, tokens.size.ramp.groove) } else { crate::style::grown(track.thickness, tokens.size.groove) }
}

/// What a thumb with the `faces` needs across its track where an adjustment made it larger there than the token `own`, else
/// 0: the thumb in the middle and the offset of its shadow on both sides.
pub(crate) fn grown_thumb(faces: &Stateful<SurfaceStyle>, thumb: f32, own: f32) -> f32 {
    let thumb = crate::style::grown(thumb, own);
    if thumb <= 0.0 {
        return 0.0;
    }
    let shadow = faces.off.rest.shadow.map_or(0.0, |shadow| {
        let [x, y] = shadow.offset;
        f32::from(x.unsigned_abs().max(y.unsigned_abs())) + f32::from(shadow.spread)
    });
    thumb + 2.0 * shadow
}

/// The three grip lines across a ridged fader cap.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct CapGrip {
    /// The lines' ink, made to stand out on the cap: change it with `SliderStyle::cap`.
    pub ink: Stateful<StyleColor>,
    /// From the middle line to each outer one, at most a quarter of the cap's length: `space.gap.item`.
    pub gap: f32,
}

impl CapGrip {
    /// The middle line marks the level. Keep all three ridges inside a compact cap.
    pub(crate) fn paint(&self, draw: &Draw<'_>, along: Along, centre: Pos2, ink: StyleColor) {
        let at = along.coord(centre);
        let offset = self.gap.min(along.thumb / 4.0);
        let length = (along.across - 2.0 * offset).max(0.0);
        for mark in [at - offset, at, at + offset] {
            cross_line(draw, along, mark, length, ink);
        }
    }
}

/// A solid cap carries its own contrast against the panel. Only the grip lines need
/// contrasting ink on the cap, leaving the edges quiet in a bank of faders.
pub(crate) fn ridged_cap(cx: &StyleCx<'_>, accent: bool) -> (Stateful<SurfaceStyle>, CapGrip) {
    let colors = &cx.tokens.color;
    let minimum = craft_theme::non_text_contrast_min(cx.contrast());
    let face = |fill| SurfaceStyle {
        fill: cx.color(fill).egui(),
        edge: SurfaceEdge::None,
        radius: UiTokens::corner(cx.tokens.shape.radius.sm),
        shadow: None,
    };
    let raised = |fill| craft_theme::ensure_contrast(fill, colors.surface.panel, minimum);
    let ink = |fill| cx.color(craft_theme::ensure_contrast(colors.surface.sunken, fill, minimum));
    let rest = raised(if accent { colors.accent.indicator } else { colors.surface.knob });
    let hover = raised(if accent { colors.line.focus } else { colors.line.mark });
    let pressed = raised(colors.accent.indicator);
    let disabled = hollow_when_disabled(cx, face(colors.state.disabled_fill));
    let cap = Stateful::new(face(rest)).off(States::new(face(rest), face(hover), face(pressed), disabled));
    let line = ink(rest);
    let ink = Stateful::new(line).off(States::new(line, ink(hover), ink(pressed), cx.color(colors.text.disabled)));
    (cap, CapGrip { ink, gap: cx.tokens.space.gap.item })
}

/// A slider's thumb over a picture: a round dot in the picture's ink (`text.on_picture`) with no edge or shadow. Disabled
/// it takes the disabled text colour.
pub(crate) fn dot(cx: &StyleCx<'_>) -> Stateful<SurfaceStyle> {
    let face = |fill: Rgba| SurfaceStyle {
        fill: cx.color(fill).egui(),
        radius: UiTokens::corner(cx.tokens.shape.radius.pill),
        edge: SurfaceEdge::None,
        shadow: None,
    };
    let (dot, disabled) = (face(cx.tokens.color.text.on_picture), hollow_when_disabled(cx, face(cx.tokens.color.text.disabled)));
    Stateful::new(dot).off(States::new(dot, dot, dot, disabled))
}

/// A range slider's thumb: a flat handle in the text colour with a muted edge, all in the disabled text colour when
/// disabled.
pub(crate) fn handle(cx: &StyleCx<'_>) -> Stateful<SurfaceStyle> {
    let text = &cx.tokens.color.text;
    let width = cx.tokens.stroke.thin;
    let face = |fill: Rgba, edge: Rgba| SurfaceStyle {
        fill: cx.color(fill).egui(),
        radius: UiTokens::corner(cx.tokens.shape.radius.sm),
        edge: SurfaceEdge::Border(Stroke::new(width, cx.color(edge).egui())),
        shadow: None,
    };
    let on = face(text.normal, text.muted);
    Stateful::new(on).off(States::new(on, on, on, hollow_when_disabled(cx, face(text.disabled, text.disabled))))
}

/// Paints a knob of `shape` with `face` over `rect` on a track along `axis`: a tab carries a line across its middle,
/// across the track, in its edge colour, as a fader's cap does.
pub(crate) fn paint_knob(draw: &Draw<'_>, rect: Rect, face: &SurfaceStyle, shape: KnobShape, axis: Axis) {
    draw.surface_styled(rect, face);
    if shape != KnobShape::Tab {
        return;
    }
    let centre = rect.center();
    let points = if axis == Axis::X {
        vec![Pos2::new(centre.x, rect.top()), Pos2::new(centre.x, rect.bottom())]
    } else {
        vec![Pos2::new(rect.left(), centre.y), Pos2::new(rect.right(), centre.y)]
    };
    let edge = match face.edge {
        SurfaceEdge::Border(stroke) => stroke.color,
        SurfaceEdge::Bevel { inner, outer, .. } => inner.unwrap_or(outer).bottom_right,
        _ => face.fill,
    };
    draw.stroke(&PaintShape::Path(points), StrokeWidth::Thin, StyleColor(edge));
}

/// Paints `points`, a pointer thumb, in the face and edge colours of `face`.
pub(crate) fn paint_pointer(draw: &Draw<'_>, points: Vec<Pos2>, face: &SurfaceStyle) {
    let edge = match face.edge {
        SurfaceEdge::Border(stroke) => stroke.color,
        SurfaceEdge::Bevel { outer, .. } => outer.bottom_right,
        _ => face.fill,
    };
    let shape = PaintShape::Polygon(points);
    draw.fill(&shape, StyleColor(face.fill));
    draw.stroke(&shape, StrokeWidth::Thin, StyleColor(edge));
}

/// The type role of the labels under labelled marks.
pub(crate) const MARK_TEXT: TypeRole = TypeRole::Caption;

/// The look of the labels under labelled marks: caption type in the muted text colour.
pub(crate) fn mark_text(cx: &StyleCx<'_>) -> TextLook {
    TextLook::new(MARK_TEXT, Stateful::new(cx.color(cx.tokens.color.text.muted)))
}

/// The groove across the middle of `rect`.
pub(crate) fn groove_rect(look: &TrackLook, rect: Rect, axis: Axis) -> Rect {
    let size = if axis == Axis::X { Vec2::new(rect.width(), look.thickness) } else { Vec2::new(look.thickness, rect.height()) };
    Rect::from_center_size(rect.center(), size)
}

/// The groove of `along` when a gradient ramp is its face: between the two end thumbs' centres, as the plain groove.
pub(crate) fn ramp_rect(look: &TrackLook, along: Along) -> Rect {
    let span = along.span();
    let size = match along.axis {
        Axis::X => Vec2::new(span.width(), look.ramp),
        _ => Vec2::new(look.ramp, span.height()),
    };
    Rect::from_center_size(span.center(), size)
}

/// Where a thumb's centre runs along a track across `rect`: from half a drawn `thumb` inside the start edge to half a
/// thumb inside the end edge, so a thumb at either end is flush with that edge. Grooves and faces run between these
/// two centres.
pub(crate) fn travel(rect: Rect, thumb: f32) -> Rangef {
    let inset = (thumb / 2.0).clamp(0.0, rect.width().max(0.0) / 2.0);
    Rangef::new(rect.left() + inset, rect.right() - inset)
}

/// A caller's look for the groove: a component shown as the face of the `GROOVE` part, such as a colour gradient. It
/// replaces the groove and the fill.
pub struct TrackFace<'a>(FaceFn<'a>);

type FaceFn<'a> = Box<dyn Fn(&mut PaintUi<'_>, PartRef) + 'a>;

impl<'a> TrackFace<'a> {
    /// A track painted by `face`.
    pub fn new<C: Show + Clone + 'a>(face: C) -> Self {
        TrackFace(Box::new(move |ui, part| ui.face(part, face.clone())))
    }

    pub(crate) fn paint(&self, ui: &mut PaintUi<'_>) {
        (self.0)(ui, GROOVE.into());
    }
}

/// The room marks keep: the gap below a tick before its label and between two labels side by side, and how near a
/// mark a drag snaps to it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct MarkSpace {
    /// The gap below a tick before its label, and between two labels side by side.
    pub label_gap: f32,
    /// How near a mark, along the track, a drag snaps to it.
    pub snap: f32,
    /// The least clear room between two labels' glyphs down a vertical track, so no two labels touch.
    pub clear: f32,
    /// The length of a mark by the tokens, which tells one an adjustment enlarged.
    own_mark: f32,
}

/// The most of the way to its nearest neighbouring mark a mark's snap reaches: a quarter, so half of every gap between
/// two marks is free travel however close the marks stand.
const SNAP_SHARE: f64 = 0.25;

impl MarkSpace {
    pub fn new(cx: &StyleCx<'_>) -> Self {
        MarkSpace {
            label_gap: cx.tokens.space.gap.tight,
            snap: cx.tokens.size.handle.md,
            clear: cx.tokens.space.gap.tight,
            own_mark: cx.track().mark_length,
        }
    }
}

/// Marks and ticks along a track.
#[derive(Clone, Default)]
pub(crate) struct Marks {
    space: MarkSpace,
    /// The values with a mark, which a drag snaps to.
    values: Vec<f64>,
    /// The labels under marks, with their values.
    labels: Vec<(f64, Label)>,
    /// Evenly spaced ticks: one more than this, none for 0.
    pub ticks: usize,
    /// The labels resolved and measured by the last `lay_out`: each label's size and its glyphs' extent down it.
    shaped: Vec<(f64, String, Vec2, Rangef)>,
}

/// A mark label's measure for [`Marks::lay_out`]: its laid-out size and its glyphs' extent down it, from its top.
pub(crate) fn label_measure(layout: &crate::primitives::TextLayout) -> (Vec2, Rangef) {
    let ink = layout.galley.mesh_bounds;
    let size = layout.size();
    (size, if ink.is_finite() && ink.height() > 0.0 { ink.y_range() } else { Rangef::new(0.0, size.y) })
}

impl Marks {
    pub fn set(&mut self, values: &[f64]) {
        self.values = values.iter().copied().filter(|value| value.is_finite()).collect();
    }

    pub fn set_labelled<L: Into<Label>>(&mut self, marks: impl IntoIterator<Item = (f64, L)>) {
        self.labels = marks.into_iter().map(|(value, label)| (value, label.into())).filter(|(value, _)| value.is_finite()).collect();
        self.values = self.labels.iter().map(|(value, _)| *value).collect();
    }

    /// Resolves and measures the labels in `look`; `measure` gives a label's size and its glyphs' extent down
    /// it ([`label_measure`]).
    pub fn lay_out(
        &mut self,
        look: &TextLook,
        space: MarkSpace,
        resolve: impl Fn(&Label) -> Label,
        measure: impl Fn(&TextRun<'_>) -> (Vec2, Rangef),
    ) {
        self.space = space;
        self.shaped = self
            .labels
            .iter()
            .map(|(value, label)| {
                let text = resolve(label).as_str().to_owned();
                let (size, ink) = measure(&TextRun::new(text.as_str()).look(look));
                (*value, text, size, ink)
            })
            .collect();
    }

    /// The span a measured label takes along the track, kept inside `whole`. Down a vertical track that is its glyphs'
    /// extent, not its line's: the line's leading is room no glyph paints, so two labels whose lines overlap there both
    /// stand, as a printed scale's do.
    fn span(scale: &Scale, along: Along, whole: Rect, value: f64, size: Vec2, ink: Rangef) -> (f32, f32) {
        let (start, end, extent) = if along.axis == Axis::X { (whole.left(), whole.right(), size.x) } else { (whole.top(), whole.bottom(), size.y) };
        let at = (along.at(scale.position(value)) - extent / 2.0).clamp(start, (end - extent).max(start));
        if along.axis == Axis::X { (at, at + extent) } else { (at + ink.min, at + ink.max) }
    }

    /// The least room between two labels' spans along `axis`: a vertical track's labels are spaced by their glyphs,
    /// which stand clear of each other; a horizontal track's by their lines, which already hold their side bearings.
    fn clear(&self, axis: Axis) -> f32 {
        if axis == Axis::X { 0.0 } else { self.space.clear }
    }

    /// Whether any measured label spans overlap along the track.
    pub fn overlaps(&self, scale: &Scale, along: Along, whole: Rect) -> bool {
        let mut spans: Vec<(f32, f32)> = self
            .shaped
            .iter()
            .filter(|(value, _, _, _)| (scale.min..=scale.max).contains(value))
            .map(|(value, _, size, ink)| Self::span(scale, along, whole, *value, *size, *ink))
            .collect();
        spans.sort_by(|a, b| a.0.total_cmp(&b.0));
        let clear = self.clear(along.axis);
        spans.windows(2).any(|pair| pair[0].1 + clear > pair[1].0)
    }

    /// These marks less each label that would overlap one kept before it: `first`'s values are tried first, then the
    /// rest in order. A mark keeps its tick and snap only with its label.
    pub fn thinned(&self, first: &Marks, scale: &Scale, along: Along, whole: Rect) -> Marks {
        let firsts = first.values.iter().filter_map(|value| self.shaped.iter().position(|(own, _, _, _)| own.total_cmp(value).is_eq()));
        let clear = self.clear(along.axis);
        let mut kept: Vec<(f32, f32)> = Vec::new();
        let mut keep = vec![false; self.shaped.len()];
        for index in firsts.chain(0..self.shaped.len()) {
            let Some((value, _, size, ink)) = self.shaped.get(index) else { continue };
            if keep[index] || !(scale.min..=scale.max).contains(value) {
                continue;
            }
            let span = Self::span(scale, along, whole, *value, *size, *ink);
            if kept.iter().all(|other| other.1 + clear <= span.0 || span.1 + clear <= other.0) {
                kept.push(span);
                keep[index] = true;
            }
        }
        let shaped: Vec<_> = self.shaped.iter().zip(&keep).filter(|(_, keep)| **keep).map(|(shaped, _)| shaped.clone()).collect();
        Marks {
            space: self.space,
            values: shaped.iter().map(|(value, _, _, _)| *value).collect(),
            labels: self.labels.iter().zip(&keep).filter(|(_, keep)| **keep).map(|(label, _)| label.clone()).collect(),
            ticks: self.ticks,
            shaped,
        }
    }

    /// The room the labels take below the track: their tallest line and the gaps around it; none without labels. A mark
    /// starts its own length under the groove, which counts once an adjustment enlarges it.
    pub fn below(&self, look: &TrackLook, axis: Axis) -> f32 {
        let extent = self.shaped.iter().map(|(_, _, size, _)| if axis == Axis::X { size.y } else { size.x }).fold(0.0, f32::max);
        if self.shaped.is_empty() {
            return 0.0;
        }
        let drop = if axis == Axis::X { crate::style::grown(look.mark_length, self.space.own_mark) } else { 0.0 };
        extent + look.mark_length + self.space.label_gap + drop
    }

    /// The least width that holds the labels in the range on one line with the label gap between each two: the width
    /// at which [`paint_marks`] keeps them all apart; none without labels.
    pub fn least_width(&self, scale: &Scale) -> f32 {
        let (count, width) = self
            .shaped
            .iter()
            .filter(|(value, _, _, _)| (scale.min..=scale.max).contains(value))
            .fold((0usize, -0.0_f32), |(count, width), (_, _, size, _)| (count + 1, width + size.x));
        let gaps = count.saturating_sub(1) as f32 * self.space.label_gap;
        width + gaps
    }

    /// The part of `rect` the track and thumbs use: all of it, less the room of the labels.
    pub fn area(&self, rect: Rect, look: &TrackLook, axis: Axis, rtl: bool) -> Rect {
        let room = self.below(look, axis);
        match axis {
            Axis::X => Rect::from_min_max(rect.min, Pos2::new(rect.max.x, (rect.max.y - room).max(rect.min.y))),
            Axis::Y if rtl => Rect::from_min_max(rect.min, Pos2::new((rect.max.x - room).max(rect.min.x), rect.max.y)),
            _ => Rect::from_min_max(Pos2::new((rect.min.x + room).min(rect.max.x), rect.min.y), rect.max),
        }
    }

    /// The marked value whose position along a track of `length` is within the snap distance of `position`. A mark
    /// reaches at most `SNAP_SHARE` of the way to its nearest neighbour, so marks set close together, as a short
    /// fader's scale, leave room between them that a drag lands on freely.
    pub fn snapped(&self, scale: &Scale, length: f32, position: f64) -> Option<f64> {
        let points: Vec<(f64, f64)> = self
            .values
            .iter()
            .copied()
            .filter(|value| (scale.min..=scale.max).contains(value))
            .map(|value| (value, scale.position(value) * f64::from(length)))
            .collect();
        let pointer = position * f64::from(length);
        // Only the mark nearest the pointer can reach it: a farther one is more than half its gap to the nearest one
        // away, past the quarter it reaches. Marks standing at one place are tied, and the first of them is taken.
        let (value, at) = points.iter().copied().min_by(|a, b| (a.1 - pointer).abs().total_cmp(&(b.1 - pointer).abs()))?;
        let gap = points.iter().map(|&(_, other)| (other - at).abs()).filter(|gap| *gap > 0.0).fold(f64::INFINITY, f64::min);
        let reach = f64::from(self.space.snap).min(gap * SNAP_SHARE);
        ((at - pointer).abs() <= reach).then_some(value)
    }
}

/// Where positions lie along a track: the area it runs in, the length of a drawn thumb along the track, which sets
/// the room kept at each end ([`travel`]), and the axis it runs along. A horizontal track starts at the reading
/// direction's start edge; a vertical one starts at the bottom whatever the direction.
#[derive(Clone, Copy)]
pub(crate) struct Along {
    pub area: Rect,
    pub flow: Flow,
    pub thumb: f32,
    /// The drawn thumb's extent across the track: a vertical track's marks stand clear of it, beside the track.
    pub across: f32,
    /// The axis the track runs along.
    pub axis: Axis,
}

impl Along {
    /// The coordinate of `point` along the track.
    pub fn coord(&self, point: Pos2) -> f32 {
        if self.axis == Axis::X { point.x } else { point.y }
    }

    /// The coordinate of `position` (0 to 1) along the track on its axis: one geometry along either axis.
    pub fn at(&self, position: f64) -> f32 {
        let travel = self.travel();
        let distance = position as f32 * travel.span();
        if self.axis == Axis::Y || self.flow.is_rtl() { travel.max - distance } else { travel.min + distance }
    }

    /// The span the thumbs' centres travel, left to right.
    pub fn travel(&self) -> Rangef {
        match self.axis {
            Axis::X => travel(self.area, self.thumb),
            _ => {
                let inset = (self.thumb / 2.0).clamp(0.0, self.area.height().max(0.0) / 2.0);
                Rangef::new(self.area.top() + inset, self.area.bottom() - inset)
            }
        }
    }

    /// The length of the travel.
    pub fn length(&self) -> f32 {
        self.travel().span()
    }

    /// The part of the area between the two end thumbs' centres, which the groove spans.
    pub fn span(&self) -> Rect {
        match self.axis {
            Axis::X => Rect::from_x_y_ranges(self.travel(), self.area.y_range()),
            _ => Rect::from_x_y_ranges(self.area.x_range(), self.travel()),
        }
    }

    /// The point of `position` on the track's centre line.
    pub fn centre(&self, position: f64) -> Pos2 {
        let at = self.at(position);
        if self.axis == Axis::X { Pos2::new(at, self.area.center().y) } else { Pos2::new(self.area.center().x, at) }
    }

    /// The distance from the area's start edge to the point of `position`, measured along the track: from the
    /// reading direction's start edge on a horizontal track, from the bottom on a vertical one. A [`Fill`] runs over
    /// these distances.
    pub fn reach(&self, position: f64) -> f32 {
        let at = self.at(position);
        match self.axis {
            Axis::X if self.flow.is_rtl() => self.area.right() - at,
            Axis::X => at - self.area.left(),
            _ => self.area.bottom() - at,
        }
    }

    /// Where a press grabs the thumb at `position`: as long as the drawn thumb and as deep as the area, cut to the
    /// area so it never reaches past the control's edge.
    pub fn thumb_rect(&self, position: f64) -> Rect {
        let (center, size) = match self.axis {
            Axis::X => (Pos2::new(self.at(position), self.area.center().y), Vec2::new(self.thumb, self.area.height())),
            _ => (Pos2::new(self.area.center().x, self.at(position)), Vec2::new(self.area.width(), self.thumb)),
        };
        Rect::from_center_size(center, size).intersect(self.area)
    }

    /// Which thumb a press moves: one within half a drawn thumb of the press, or the one a press off the thumbs
    /// reaches; `span` lets a press between two thumbs drag both.
    pub fn pick(&self, span: bool) -> Pick {
        Pick { reach: self.thumb / 2.0, overlap: self.thumb, period: 0.0, span }
    }
}

/// The colours of marks and their labels, and the look the labels were laid out in ([`Marks::lay_out`]).
pub(crate) struct MarkInk<'a> {
    pub marks: StyleColor,
    pub labels: StyleColor,
    pub text: &'a TextLook,
}

/// Paints the ticks, the marks and the labels under the groove of `along`, the labels kept inside `whole`; beside the
/// groove of a vertical track. The groove is the slider's line: a row label beside it lines up with the groove, not
/// with a mark's label.
pub(crate) fn paint_marks(draw: &Draw<'_>, look: &TrackLook, marks: &Marks, scale: &Scale, along: Along, whole: Rect, ink: &MarkInk<'_>) {
    draw.line_center(along.area.center().y);
    if along.axis == Axis::Y {
        // The ticks and labels stand beside the track, clear of the thumb that rides across it (a fader's cap), so the
        // thumb never covers a label.
        let half = look.thickness.max(along.across) / 2.0;
        let edge = if along.flow.is_rtl() { along.area.center().x + half } else { along.area.center().x - half };
        let ticks = (marks.ticks > 0).then(|| (0..=marks.ticks).map(|at| at as f64 / marks.ticks as f64));
        let positions = ticks
            .into_iter()
            .flatten()
            .chain(marks.values.iter().filter(|value| (scale.min..=scale.max).contains(value)).map(|value| scale.position(*value)));
        for position in positions {
            let x = if along.flow.is_rtl() { edge } else { edge - look.mark_length };
            let line = Rect::from_min_size(Pos2::new(x, along.at(position) - look.mark_width / 2.0), Vec2::new(look.mark_length, look.mark_width));
            draw.fill(&PaintShape::Rect(line, CornerRadius::ZERO), ink.marks);
        }
        for (value, text, size, _) in &marks.shaped {
            if !(scale.min..=scale.max).contains(value) {
                continue;
            }
            let x = if along.flow.is_rtl() {
                edge + look.mark_length + marks.space.label_gap
            } else {
                edge - look.mark_length - marks.space.label_gap - size.x
            };
            let y = (along.at(scale.position(*value)) - size.y / 2.0).clamp(whole.top(), (whole.bottom() - size.y).max(whole.top()));
            draw.text(Rect::from_min_size(Pos2::new(x, y), *size), &TextRun::new(text.as_str()).look(ink.text).color(ink.labels));
        }
        return;
    }
    let top = groove_rect(look, along.area, Axis::X).bottom() + look.mark_length;
    let ticks = (marks.ticks > 0).then(|| (0..=marks.ticks).map(|at| at as f64 / marks.ticks as f64));
    let positions = ticks
        .into_iter()
        .flatten()
        .chain(marks.values.iter().filter(|value| (scale.min..=scale.max).contains(value)).map(|value| scale.position(*value)));
    for position in positions {
        let line = Rect::from_min_size(Pos2::new(along.at(position) - look.mark_width / 2.0, top), Vec2::new(look.mark_width, look.mark_length));
        draw.fill(&PaintShape::Rect(line, CornerRadius::ZERO), ink.marks);
    }
    let label_top = top + look.mark_length + marks.space.label_gap;
    for (start, text, size) in label_starts(marks, scale, along, whole) {
        draw.text(Rect::from_min_size(Pos2::new(start, label_top), size), &TextRun::new(text).look(ink.text).color(ink.labels));
    }
}

/// The left edges of the labels in the range: each centred on its mark and kept inside
/// `whole`. Where neighbours would come closer than the label gap, they move apart, as far as `whole` allows.
fn label_starts<'m>(marks: &'m Marks, scale: &Scale, along: Along, whole: Rect) -> Vec<(f32, &'m str, Vec2)> {
    let mut labels: Vec<(f32, &str, Vec2)> = marks
        .shaped
        .iter()
        .filter(|(value, _, _, _)| (scale.min..=scale.max).contains(value))
        .map(|(value, text, size, _)| (along.at(scale.position(*value)), text.as_str(), *size))
        .collect();
    let room = whole.x_range();
    // In the order of the marks along the track, so a label never passes the label of a neighbouring mark.
    labels.sort_by(|a, b| a.0.total_cmp(&b.0));
    for label in &mut labels {
        let width = label.2.x;
        label.0 = (label.0 - width / 2.0).clamp(room.min, (room.max - width).max(room.min));
    }
    let gap = marks.space.label_gap;
    for i in 1..labels.len() {
        let before = labels[i - 1];
        labels[i].0 = labels[i].0.max(before.0 + before.2.x + gap);
    }
    let mut end = room.max + gap;
    for label in labels.iter_mut().rev() {
        label.0 = label.0.min(end - gap - label.2.x).max(room.min);
        end = label.0;
    }
    labels
}

/// The two ends of a trimmed span (`start`, `end`), each a line `height` long across the middle of the track in
/// `color`. An end outside the scale's range is not drawn.
pub(crate) fn paint_trim(draw: &Draw<'_>, (start, end): (f64, f64), scale: &Scale, along: Along, height: f32, color: StyleColor) {
    for value in [start, end].into_iter().filter(|value| (scale.min..=scale.max).contains(value)) {
        cross_line(draw, along, along.at(scale.position(value)), height, color);
    }
}

/// A thin line `length` long across the middle of the track, at the coordinate `at` along it.
pub(crate) fn cross_line(draw: &Draw<'_>, along: Along, at: f32, length: f32, color: StyleColor) {
    let middle = along.area.center();
    let points = match along.axis {
        Axis::X => vec![Pos2::new(at, middle.y - length / 2.0), Pos2::new(at, middle.y + length / 2.0)],
        _ => vec![Pos2::new(middle.x - length / 2.0, at), Pos2::new(middle.x + length / 2.0, at)],
    };
    draw.stroke(&PaintShape::Path(points), StrokeWidth::Thin, color);
}

/// The part of the groove painted in `color`, from `from` to `to` along the track, measured from the area's start edge.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Fill {
    pub color: StyleColor,
    pub from: f32,
    pub to: f32,
}

/// Paints the groove of `along` in `groove`, and `fill` over it. The groove runs from the centre of a thumb at the
/// start to that of a thumb at the end, so a thumb at either end sits over the groove's end.
pub(crate) fn paint(draw: &Draw<'_>, look: &TrackLook, along: Along, groove: StyleColor, fill: Option<Fill>) {
    let span = along.span();
    let track = groove_rect(look, span, along.axis);
    let inset = match along.axis {
        Axis::X => track.left() - along.area.left(),
        _ => along.area.bottom() - track.bottom(),
    };
    let round = CornerRadius::same((look.thickness / 2.0).round() as u8);
    draw.fill(&PaintShape::Rect(track, round), groove);
    if let Some(fill) = fill {
        let (from, to) = ((fill.from - inset).max(0.0), (fill.to - inset).max(0.0));
        let filled = match along.axis {
            Axis::X => Flow::new(track, along.flow.is_rtl()).span(from, (to - from).max(0.0)),
            _ => Rect::from_min_max(
                Pos2::new(track.left(), (track.bottom() - to).max(track.top())),
                Pos2::new(track.right(), (track.bottom() - from).min(track.bottom())),
            ),
        };
        draw.fill(&PaintShape::Rect(filled, round), fill.color);
    }
}

/// How positions along a slider's track map to values.
#[derive(Clone, Copy, Debug, Default)]
#[non_exhaustive]
pub enum SliderScale {
    /// Equal distances are equal changes.
    #[default]
    Linear,
    /// Equal distances are equal ratios, as brush sizes want. The range must start above zero.
    Log,
    /// The value grows with the position raised to the exponent: above 1 the start edge gets more room, below 1 the
    /// end edge. The exponent must be positive.
    Power(f32),
    /// Piecewise linear over ascending `(value, position)` pairs; a table not ascending in both falls back to `Linear`.
    Table(&'static [(f64, f64)]),
    /// A caller's increasing, mutually inverse projection between model values and track positions. Each callback
    /// receives the ascending range bounds. `position(value, min, max)` returns a fraction from 0 to 1;
    /// `value_at(position, min, max)` returns a model value in the range. Both must map the endpoints to endpoints.
    ///
    /// Only the track is curved: text, steps, wheel notches and accessibility remain in model units. Inputs and
    /// outputs are clamped to their ranges; a non-finite output falls back to the corresponding linear projection.
    /// The caller owns monotonicity and the inverse relationship; the widget does not sample or fit the curve.
    #[non_exhaustive]
    Custom {
        /// The track fraction for a model value.
        position: fn(f64, f64, f64) -> f64,
        /// The model value at a track fraction.
        value_at: fn(f64, f64, f64) -> f64,
    },
}

impl SliderScale {
    /// A caller's own projection: `position(value, min, max)` gives the track fraction, `value_at(position, min, max)`
    /// the model value. The variant is `#[non_exhaustive]`, so this is how a caller outside the crate builds one.
    #[must_use]
    pub const fn custom(position: fn(f64, f64, f64) -> f64, value_at: fn(f64, f64, f64) -> f64) -> Self {
        SliderScale::Custom { position, value_at }
    }

    /// Where `value` lies along a track over `range`, 0 at the start edge and 1 at the end edge: the track mapping for
    /// code that draws a value on its own axis.
    pub fn position(self, range: &RangeInclusive<f64>, value: f64) -> f64 {
        Scale::new(range, None, self).position(value)
    }

    /// The value at `position` (0 to 1) along a track over `range`: the inverse of [`SliderScale::position`].
    pub fn value_at(self, range: &RangeInclusive<f64>, position: f64) -> f64 {
        Scale::new(range, None, self).at_position(position)
    }
}

impl PartialEq for SliderScale {
    fn eq(&self, other: &Self) -> bool {
        match (*self, *other) {
            (Self::Linear, Self::Linear) | (Self::Log, Self::Log) => true,
            (Self::Power(a), Self::Power(b)) => a == b,
            (Self::Table(a), Self::Table(b)) => a == b,
            (Self::Custom { position: a, value_at: b }, Self::Custom { position: c, value_at: d }) => {
                std::ptr::fn_addr_eq(a, c) && std::ptr::fn_addr_eq(b, d)
            }
            _ => false,
        }
    }
}

/// The decimals of a track's value text when it has no step.
const STEPLESS_DECIMALS: usize = 1;

/// A range with an optional step and the scale that spreads it over a track.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Scale {
    pub min: f64,
    pub max: f64,
    step: Option<f64>,
    kind: SliderScale,
    /// The decimals typed values keep, where the control knows them ([`Scale::places`]).
    typed: Option<usize>,
    /// How a value is rounded before the host gets it, where the control knows it.
    committed: Option<Committed>,
    /// The decimals the host keeps of a value, where the control knows them.
    stored: Option<usize>,
}

/// How a number field around a slider rounds the slider's value: to `places` decimals of the unit it shows, `scale` of
/// which make one of the slider's, and into its own range from `low` to `high` in the shown unit.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Committed {
    pub places: usize,
    pub scale: f64,
    pub low: f64,
    pub high: f64,
}

impl Committed {
    /// The slider's `value` as the field gives it to the host.
    fn landed(&self, value: f64) -> f64 {
        round_to(value * self.scale, self.places).max(self.low).min(self.high) / self.scale
    }
}

/// Whether a table is usable: at least two finite pairs, ascending in both value and position.
fn table_fits(table: &[(f64, f64)]) -> bool {
    table.len() >= 2
        && table.iter().all(|(v, p)| v.is_finite() && p.is_finite())
        && table.windows(2).all(|w| matches!(w, [a, b] if b.0 > a.0 && b.1 > a.1))
}

/// Piecewise-linear lookup in a fitting table: value to position, or position to value with `inverse`. Inputs past
/// the ends clamp to the first or last pair.
fn table_map(table: &[(f64, f64)], x: f64, inverse: bool) -> f64 {
    let key = |pair: &(f64, f64)| if inverse { (pair.1, pair.0) } else { *pair };
    let (Some(first), Some(last)) = (table.first().map(key), table.last().map(key)) else { return x };
    if !x.is_finite() || x <= first.0 {
        return first.1;
    }
    if x >= last.0 {
        return last.1;
    }
    for w in table.windows(2) {
        if let [a, b] = w {
            let (a, b) = (key(a), key(b));
            if x <= b.0 {
                let span = b.0 - a.0;
                return if span > 0.0 { a.1 + (x - a.0) / span * (b.1 - a.1) } else { a.1 };
            }
        }
    }
    last.1
}

/// `value` as a number a track can show: `None` while it is mixed, and when it is NaN or infinite.
pub fn finite(value: Option<&f64>) -> Option<f64> {
    value.copied().filter(|value| value.is_finite())
}

/// One Page key's change along a log track: a tenth of the track.
const LARGE_POSITION: f64 = 0.1;

impl Scale {
    /// The effective scale, after validating its range.
    pub fn kind(&self) -> SliderScale {
        self.kind
    }
    /// The range in ascending order. A step that is not a positive number is none. A scale that does not fit the
    /// range stays linear.
    pub fn new(range: &RangeInclusive<f64>, step: Option<f64>, kind: SliderScale) -> Self {
        let (a, b) = (*range.start(), *range.end());
        debug_assert!(a.is_finite() && b.is_finite(), "a slider's range needs finite bounds, not {a}..={b}");
        let (min, max) = if a <= b { (a, b) } else { (b, a) };
        let fits = match kind {
            SliderScale::Linear | SliderScale::Custom { .. } => true,
            SliderScale::Power(k) => k.is_finite() && k > 0.0,
            SliderScale::Log => min > 0.0 && max > min,
            SliderScale::Table(table) => table_fits(table),
        };
        debug_assert!(fits, "a slider's {kind:?} scale does not fit {min}..={max}");
        let step = step.filter(|step| step.is_finite() && *step > 0.0);
        Scale { min, max, step, kind: if fits { kind } else { SliderScale::Linear }, typed: None, committed: None, stored: None }
    }

    /// The scale of values that keep `typed` decimals when typed, and that are rounded as `committed` says and then, in
    /// the host, to `stored` decimals.
    pub fn places(self, typed: Option<usize>, committed: Option<Committed>, stored: Option<usize>) -> Self {
        Scale { typed, committed, stored, ..self }
    }

    pub fn span(&self) -> f64 {
        self.max - self.min
    }

    /// Where `value` lies along the track, 0 at the start edge and 1 at the end edge.
    pub fn position(&self, value: f64) -> f64 {
        if self.span() <= 0.0 {
            return 0.0;
        }
        let linear = ((value - self.min) / self.span()).clamp(0.0, 1.0);
        match self.kind {
            SliderScale::Linear => linear,
            SliderScale::Power(k) => linear.powf(1.0 / f64::from(k)),
            SliderScale::Log => ((value.max(self.min) / self.min).ln() / (self.max / self.min).ln()).clamp(0.0, 1.0),
            SliderScale::Table(table) => table_map(table, value, false),
            SliderScale::Custom { position, .. } => {
                let value = self.place(value);
                let projected = position(value, self.min, self.max);
                if projected.is_finite() { projected.clamp(0.0, 1.0) } else { (value - self.min) / self.span() }
            }
        }
    }

    /// The value at `position` along the track, unsnapped: the inverse of [`Scale::position`].
    pub fn at_position(&self, position: f64) -> f64 {
        let t = position.clamp(0.0, 1.0);
        match self.kind {
            SliderScale::Linear => self.min + t * self.span(),
            SliderScale::Power(k) => self.min + t.powf(f64::from(k)) * self.span(),
            SliderScale::Log => self.min * (self.max / self.min).powf(t),
            SliderScale::Table(table) => table_map(table, t, true),
            SliderScale::Custom { value_at, .. } => {
                let t = if t.is_finite() { t } else { 0.0 };
                if self.span() <= 0.0 {
                    return self.min;
                }
                let projected = value_at(t, self.min, self.max);
                if projected.is_finite() { self.place(projected) } else { self.min + t * self.span() }
            }
        }
    }

    /// The value in the range, and at the start when it is not a finite number.
    pub fn place(&self, value: f64) -> f64 {
        if value.is_finite() { value.clamp(self.min, self.max) } else { self.min }
    }

    /// The value halfway along the track.
    pub fn middle(&self) -> f64 {
        self.at_position(0.5)
    }

    /// The value on the nearest stop when there is a step: a multiple of the step from the start, or the end. A value
    /// on a stop stays as it is.
    pub fn snap(&self, value: f64) -> f64 {
        let value = self.place(value);
        self.step.map_or(value, |step| snap_to_step(value, step, self.min, self.min..=self.max))
    }

    /// `value` as a track's value text: in the step's decimals, or in one decimal without a step.
    pub fn text(&self, units: &crate::runtime::env::Units, value: f64) -> String {
        let decimals = self.step.map_or(STEPLESS_DECIMALS, craft_behavior::decimals_for_step);
        units.number(value, decimals..=decimals)
    }

    /// The change of one arrow press: the step, or a hundredth of the range.
    pub fn small(&self) -> f64 {
        self.step.unwrap_or(self.span() * STEP_SHARE)
    }

    /// Whether keys and the wheel move along the track instead of through values: a log scale with no step, where a
    /// fixed change of value would be too coarse at the start and too fine at the end.
    fn by_position(&self) -> bool {
        self.kind == SliderScale::Log && self.step.is_none()
    }

    /// The change of one arrow press along the track on a log scale: a tenth of a decade.
    fn small_position(&self) -> f64 {
        0.1 / (self.max / self.min).log10()
    }

    /// The steps from `value`: over values with no end, which [`Scale::settled`] holds to the bounds, or between
    /// `low` and `high` over positions along the track where keys move by position. `notch` is one wheel notch in
    /// values; a positional scale takes its own small step.
    fn steps(&self, value: f64, (low, high): (f64, f64), notch: Option<f64>) -> ValueSteps {
        if self.by_position() {
            return ValueSteps::new(self.position(value), self.position(low), self.position(high), self.small_position(), LARGE_POSITION);
        }
        let small = self.small();
        let steps = ValueSteps::new(value, f64::NEG_INFINITY, f64::INFINITY, small, small * LARGE_STEPS);
        match notch {
            Some(notch) => steps.notch(notch),
            None => steps,
        }
    }

    /// The value a result of [`Scale::steps`] from `from` stands for, on its stops and between `low` and `high`. A
    /// move from between two stops goes to the next stop in its direction first, however short it is, and then on by
    /// the rest of its steps, as a number field's does ([`crate::text::NumberField`]). A fine move from an f32 rounding of
    /// a stop stays there: the stop itself can lie behind it.
    pub fn settled(&self, from: f64, next: f64, (low, high): (f64, f64)) -> f64 {
        let Some(step) = self.step.filter(|_| (low..=high).contains(&from)) else { return self.nearest(next, (low, high)) };
        let value = self.nearest(self.stop_past(from, next, step).unwrap_or(next), (low, high));
        let behind = if next > from { value < from } else { value > from };
        if behind { from } else { value }
    }

    /// The value nearest a result of [`Scale::steps`], on the stops and between `low` and `high`.
    fn nearest(&self, next: f64, (low, high): (f64, f64)) -> f64 {
        let value = if self.by_position() { self.at_position(next) } else { next };
        self.snap(value.clamp(low, high)).clamp(low, high)
    }

    /// Whether the scale has stops of its own.
    pub fn has_step(&self) -> bool {
        self.step.is_some()
    }

    /// Whether `from` lies on a stop of `step`. An f32 rounding does not take a value off its stop.
    fn on_stop(&self, from: f64, step: f64) -> bool {
        let at = (from - self.min) / step;
        let tolerance = grid_tolerance(from, from.abs().max(self.min.abs()) / step, self.typed);
        // A step widened from an f32 (0.1 as 0.10000000149) has its stops at the decimals it stands for.
        let written = craft_behavior::decimals_for_step(step).max(craft_behavior::decimals_for_step(self.min));
        (at - at.round()).abs() < tolerance || round_to(self.min + step * at.round(), written) == from
    }

    /// Where a move by `delta` from `from` ends on a scale whose values come back at its start after `period`. The stops
    /// are those of one period, counted from the start, so the one after the last is the start, also where the period is
    /// no multiple of the step. A move from between two stops goes to the next one in its direction first, and a fine
    /// move from a stop stays there. The result is not wrapped: it lies past `from` in the direction of the move.
    pub fn stop_round(&self, from: f64, delta: f64, period: f64) -> f64 {
        let Some(step) = self.step else { return from + delta };
        let (steps, on_stop) = ((delta.abs() / step).round(), self.on_stop(from, step));
        if delta == 0.0 || (on_stop && steps < 1.0) {
            return from;
        }
        let at = (from - self.min) / step;
        let (first, on) = match (on_stop, delta > 0.0) {
            (true, true) => (at.round() + 1.0, 1.0),
            (true, false) => (at.round() - 1.0, -1.0),
            (false, true) => (at.ceil(), 1.0),
            (false, false) => (at.floor(), -1.0),
        };
        let stop = first + on * (steps.max(1.0) - 1.0);
        let mut stops = (period / step).ceil().max(1.0);
        // Float rounding can leave a period of whole steps a little above their count. The last stop is then the end of the
        // period, which is the start again.
        // The most the rounding of the two bounds, the step and their arithmetic adds up to:
        let rounding = f64::EPSILON * (self.min.abs() + 3.0 * period);
        if stops > 1.0 && period - step * (stops - 1.0) <= rounding {
            stops -= 1.0;
        }
        self.min + step * stop.rem_euclid(stops) + period * (stop / stops).floor()
    }

    /// The stop a move from `from` to `next` reaches when `from` lies between two stops or the host would round the next
    /// stop back to `from`; `None` when the move already ends on its stop, when it has no end (Home and End) and when it
    /// goes nowhere. A stop the host rounds back to `from` does not count: stops at 0.05 and 0.25 in a host that keeps one
    /// decimal take 0.3 down to 0.05.
    fn stop_past(&self, from: f64, next: f64, step: f64) -> Option<f64> {
        let at = (from - self.min) / step;
        let on_stop = self.on_stop(from, step);
        if !next.is_finite() || next == from {
            return None;
        }
        let up = next > from;
        let toward = |at: f64, by: f64| if up { (at + by).ceil() } else { (at - by).floor() };
        // The host holds the rounded value to the range: from an end off its decimals, a stop can round to one past it.
        // A field around the slider holds it to its own range too, which can be narrower.
        let kept = |stop: f64| {
            let value = self.min + step * stop;
            let value = self.committed.map_or(value, |committed| committed.landed(value));
            self.stored.map_or(value, |places| round_to(value, places)).clamp(self.min, self.max)
        };
        let rounds = self.committed.is_some() || self.stored.is_some();
        // The way through another shown unit can lose the last bits.
        let converts = self.committed.is_some_and(|committed| committed.scale != 1.0);
        let lost = if converts { 4.0 * f64::EPSILON * from.abs() } else { 0.0 };
        let stays = |stop: f64| rounds && (kept(stop) - from).abs() <= lost;
        let steps = ((next - from).abs() / step).round();
        let mut first = if on_stop { toward(at.round(), 1.0) } else { toward(at, 0.0) };
        if on_stop && (steps < 1.0 || !stays(first)) {
            return None;
        }
        if stays(first) {
            // Rounding keeps the order of the stops, so those that give `from` come first and all others after them.
            // Doubling the distance finds one of the others, or passes the end of the range; halving finds the first.
            let past_end = ((self.span() / step).ceil() as u64).saturating_add(1);
            let (mut same, mut other) = (0_u64, 1_u64);
            while other < past_end && stays(toward(first, other as f64)) {
                (same, other) = (other, other.saturating_mul(2));
            }
            while other - same > 1 {
                let middle = same + (other - same) / 2;
                if stays(toward(first, middle as f64)) {
                    same = middle;
                } else {
                    other = middle;
                }
            }
            first = toward(first, other as f64);
        }
        let more = steps.max(1.0) - 1.0;
        Some(self.min + step * toward(first, more))
    }

    /// The value a move gives from `value`, kept between `low` and `high`.
    pub fn stepped(&self, value: f64, bounds: (f64, f64), mv: NavMove, mods: MoveMods) -> Option<f64> {
        let StepResult::Set(next) = step_value(&self.steps(value, bounds, None), ValueAxes::Both, mv, mods) else { return None };
        Some(self.settled(value, next, bounds))
    }

    /// The value a wheel event gives from `value`, kept between `low` and `high`: one notch is `notch` values, the
    /// step by default.
    pub fn wheeled(&self, value: f64, bounds: (f64, f64), wheel: &Wheel, rtl: bool, notch: Option<f64>) -> Option<f64> {
        let StepResult::Set(next) = wheel_step(&self.steps(value, bounds, notch), ValueAxes::Both, wheel, rtl) else { return None };
        // A notch of its own size is a distance to travel, not a count of stops: it goes to the stop nearest its end.
        let by_stops = notch.is_none_or(|notch| notch == self.small());
        Some(if by_stops { self.settled(value, next, bounds) } else { self.nearest(next, bounds) })
    }
}

/// What a press on a track moves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Press {
    /// The thumb under the press, by the pointer's travel: a click on it changes nothing.
    Grab(usize),
    /// The nearest thumb, to the pointer: the press is off the thumbs.
    Jump(usize),
    /// Overlapping thumbs under the press: a left drag moves the first of them, a right drag the last.
    Either { first: usize, last: usize },
    /// Between two thumbs, where the track allows it (`Pick::span`): the thumbs move together by the pointer's travel.
    Span,
}

impl Press {
    /// The thumb the press moves with the pointer at `x`, from `origin`.
    pub fn thumb(self, origin: f32, x: f32) -> Option<usize> {
        match self {
            Press::Grab(i) | Press::Jump(i) => Some(i),
            Press::Either { first, .. } if x < origin => Some(first),
            Press::Either { last, .. } if x > origin => Some(last),
            Press::Either { .. } | Press::Span => None,
        }
    }

    /// The press moves a thumb by the pointer's travel instead of taking it to the pointer.
    pub fn grabs(self) -> bool {
        !matches!(self, Press::Jump(_))
    }

    /// Whether the press can move thumb `i`: the one it grabs or jumps, either of overlapping thumbs, or every thumb
    /// of a span.
    pub fn moves(self, i: usize) -> bool {
        match self {
            Press::Grab(j) | Press::Jump(j) => i == j,
            Press::Either { first, last } => i == first || i == last,
            Press::Span => true,
        }
    }
}

/// The ring round a thumb that takes the hover look: the thumb a press at the pointer would move, or the one a drag
/// moves.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct ThumbRing {
    /// The ring's colour, clear at rest.
    pub color: Stateful<StyleColor>,
    /// The ring's width. The ring lies outside the thumb and takes no room of its own.
    pub width: f32,
    /// The room between a surface thumb's edge and the ring; a pointer's ring touches it.
    pub gap: f32,
}

impl ThumbRing {
    pub fn new(cx: &StyleCx<'_>) -> Self {
        let (clear, soft) = (cx.color(Rgba::TRANSPARENT), cx.color(cx.tokens.color.accent.soft));
        ThumbRing {
            color: Stateful::new(clear).off(States::new(clear, soft, soft, clear)),
            width: cx.tokens.stroke.thick,
            gap: cx.tokens.space.gap.tight,
        }
    }

    /// Paints the ring in `color` round a surface thumb over `rect` with `corner`, clear of its edge.
    pub fn paint_round(&self, draw: &Draw<'_>, rect: Rect, corner: CornerRadius, color: StyleColor) {
        if color.egui().a() == 0 {
            return;
        }
        let out = self.gap + self.width / 2.0;
        let grow = |r: u8| (f32::from(r) + out).round().min(f32::from(u8::MAX)) as u8;
        let corner = CornerRadius { nw: grow(corner.nw), ne: grow(corner.ne), sw: grow(corner.sw), se: grow(corner.se) };
        draw.stroke(&PaintShape::Rect(rect.expand(out), corner), DataWidth::points(self.width), color);
    }

    /// Paints the ring in `color` round a pointer thumb, the triangle `points`: the triangle grown by the ring's width,
    /// under the thumb.
    pub fn paint_pointer(&self, draw: &Draw<'_>, points: &[Pos2], color: StyleColor) {
        if color.egui().a() != 0 {
            draw.fill(&PaintShape::Polygon(grown(points, self.width)), color);
        }
    }
}

/// Whether thumb `i` takes the hover look: the running drag's press moves it, or else a press at the pointer would.
pub(crate) fn lit(running: Option<Press>, hovered: Option<Press>, i: usize) -> bool {
    running.or(hovered).is_some_and(|press| press.moves(i))
}

/// The triangle grown by `out` on every side: its sides move out by `out` when it scales about its incentre.
pub(crate) fn grown(points: &[Pos2], out: f32) -> Vec<Pos2> {
    let len = |a: Pos2, b: Pos2| (a - b).length();
    let (a, b, c) = (len(points[1], points[2]), len(points[0], points[2]), len(points[0], points[1]));
    let perimeter = a + b + c;
    if perimeter <= 0.0 {
        return points.to_vec();
    }
    let centre = ((points[0].to_vec2() * a + points[1].to_vec2() * b + points[2].to_vec2() * c) / perimeter).to_pos2();
    let width = points[1].x.max(points[2].x) - points[1].x.min(points[2].x);
    let height = points[1].y - points[0].y;
    let radius = width * height / perimeter;
    if radius <= 0.0 {
        return points.to_vec();
    }
    let k = (radius + out) / radius;
    points.iter().map(|p| centre + (*p - centre) * k).collect()
}

/// Where the pointer was when the press began and where it is, once a drag has started.
pub(crate) fn pointer(state: &PressState) -> Option<(Pos2, Pos2)> {
    match state.phase {
        PressPhase::DragStart { start, pos, .. } | PressPhase::Drag { start, pos, .. } | PressPhase::Release { start, pos, .. } => {
            Some((start.origin, pos))
        }
        _ => None,
    }
}

/// Which thumb a press at a point moves, for thumbs at given places along a track.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Pick {
    /// A press within this distance of a thumb's centre grabs it.
    pub reach: f32,
    /// Thumbs whose centres are closer than this overlap.
    pub overlap: f32,
    /// A wrapping track's period in points; 0 when it does not wrap.
    pub period: f32,
    /// A press between two thumbs drags them together instead of moving the nearer one.
    pub span: bool,
}

impl Pick {
    /// `a - b` in points along the track, the short way round on a wrapping track.
    fn d(&self, a: f32, b: f32) -> f32 {
        let d = a - b;
        if self.period > 0.0 { d - self.period * (d / self.period).round() } else { d }
    }

    /// What a press at `x` moves, with the thumbs' centres at `xs`, all coordinates along the track.
    pub fn press(&self, xs: &[f32], x: f32) -> Option<Press> {
        let d = |i: usize| self.d(x, xs[i]).abs();
        let nearest = (0..xs.len()).min_by(|&a, &b| d(a).total_cmp(&d(b)))?;
        let at = xs[nearest];
        let on = d(nearest) <= self.reach;
        // Thumbs stacked at one place: the side of the press picks, as a drag's direction does on them.
        let group = |i: usize| if on { d(i) <= self.reach && self.d(xs[i], at).abs() < self.overlap } else { self.d(xs[i], at) == 0.0 };
        let first = (0..xs.len()).find(|&i| group(i)).unwrap_or(nearest);
        let last = (0..xs.len()).rev().find(|&i| group(i)).unwrap_or(nearest);
        let between = xs.iter().any(|&other| other < x) && xs.iter().any(|&other| other > x);
        Some(match (on, first == last) {
            (false, _) if self.span && between => Press::Span,
            (true, true) => Press::Grab(nearest),
            (true, false) => Press::Either { first, last },
            (false, _) if self.d(x, at) < 0.0 => Press::Jump(first),
            (false, _) => Press::Jump(last),
        })
    }
}

/// Turns a press into the value of the thumb it moves, in `units` along a track whose thumbs' centres run over `track`.
pub(crate) struct Travel {
    pub track: Range<f32>,
    pub units: RangeInclusive<f64>,
    pub rtl: bool,
    pub axis: Axis,
}

impl Travel {
    /// The value a press gives the thumb that was at `from` when the gesture began, `None` while it gives none. A
    /// grab moves the thumb by the pointer's travel, Shift ten times as far; a jump puts it at the pointer. Alt
    /// scales a drag finer when `fine`; a click passes false, so it lands where it points.
    pub fn value(&self, press: Press, from: f64, state: &PressState, fine: bool) -> Option<f64> {
        self.value_with_modifiers(press, from, state, fine, craft_behavior::DragModifiers::default())
    }

    /// The same travel with caller-selected pointer bindings; clicks still land without fine scaling. The track is
    /// given in ascending coordinates; a vertical one runs from the bottom, so its value rises as the pointer moves up.
    pub fn value_with_modifiers(
        &self,
        press: Press,
        from: f64,
        state: &PressState,
        fine: bool,
        modifiers: craft_behavior::DragModifiers,
    ) -> Option<f64> {
        let drag = if press.grabs() {
            let length = f64::from(self.track.end - self.track.start);
            let rate = if length > 0.0 { (self.units.end() - self.units.start()) / length } else { 0.0 };
            ValueDrag::relative(rate, f64::NEG_INFINITY..=f64::INFINITY).coarse(LARGE_STEPS)
        } else {
            let track = if self.axis == Axis::Y { self.track.end..self.track.start } else { self.track.clone() };
            ValueDrag::absolute(track, self.units.clone())
        };
        let drag = drag.axis(self.axis);
        let drag = if fine { drag } else { drag.fine(1.0) };
        drag.modifiers(modifiers).value(from, state, self.rtl)
    }
}
