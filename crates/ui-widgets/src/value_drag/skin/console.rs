//! `ConsoleSkin`: a mixing console's look, painted in code. The knob is a shaded disc with a ring and a pointer
//! inside an arc lit from its centre to the value; the fader is a narrow dark slot with a tall lit cap whose groove
//! marks the value, the slot lit from the fill's start to the value when the slider fills its track.

use super::{DialFace, SkinCx, SkinPainter, SliderHandle, SliderTrack};
use crate::style::UiTokens;
use crate::value_drag::SliderThumb;
use craft_behavior::Axis;
use craft_theme::ColorTokens;
use egui::{Color32, Pos2, Rect, Shape, Stroke, Vec2};
use std::hash::{DefaultHasher, Hash, Hasher};

/// The knob's radius as a share of half the dial's side, before the arc round it.
const KNOB_SHARE: f32 = 0.84;
/// From the knob's edge to the arc's centre line.
const ARC_GAP: f32 = 2.5;
/// The arc's line width.
const ARC_WIDTH: f32 = 2.0;
/// The points along the arc's whole sweep.
const ARC_POINTS: usize = 24;
/// How far below the knob its shadow falls.
const KNOB_DROP: f32 = 1.0;
/// The knob's shadow's opacity, of 255.
const KNOB_SHADOW: u8 = 90;
/// How far the knob face blends towards the theme's light edge at its top and towards its shadow at its bottom.
const KNOB_SHADES: [f32; 2] = [0.14, 0.2];
/// The ring's line width.
const RING_WIDTH: f32 = 1.5;
/// The pointer's line width.
const POINTER_WIDTH: f32 = 2.0;
/// Where the pointer starts, as a share of the knob's radius from its centre.
const POINTER_FROM: f32 = 0.15;
/// From the knob's edge to the pointer's tip.
const POINTER_INSET: f32 = 2.5;
/// The sweep a dial without one draws its arc over: 135 degrees either side of 12 o'clock.
const DEFAULT_SWEEP: f32 = 135.0;

/// The fader slot's width.
const SLOT_WIDTH: f32 = 4.0;
/// The fader slot's corner radius.
const SLOT_RADIUS: f32 = 2.0;
/// The opacity of the slot's shaded left edge and lit right edge, of 255.
const SLOT_EDGES: [u8; 2] = [120, 18];
/// The cap's length along the track.
const CAP_LENGTH: f32 = 40.0;
/// The least and the most the cap's width across the track may be.
const CAP_WIDTH: (f32, f32) = (16.0, 18.0);
/// The cap's corner radius.
const CAP_RADIUS: f32 = 3.0;
/// The cap's shadow: how far below it falls, how far past the cap it spreads, its corner radius and its opacity.
const CAP_SHADOW: (f32, f32, f32, u8) = (2.0, 1.0, 4.0, 80);
/// The opacity of the lit line along the cap's top, of 255.
const CAP_SHINE: u8 = 110;
/// The width of the groove across the cap at the value.
const CAP_GROOVE: f32 = 2.0;
/// The half-height and the depth of the notches in the cap's sides at the value.
const CAP_NOTCH: (f32, f32) = (3.0, 2.5);

/// The colours of the console skin. [`ConsolePalette::from_theme`] takes them from theme tokens; an app whose console
/// colours live outside the theme passes its own with [`ConsoleSkin::with_palette`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct ConsolePalette {
    /// The knob's face, shaded lighter at the top and darker at the bottom.
    pub knob: Color32,
    /// The ring round the knob's face.
    pub ring: Color32,
    /// The knob's pointer.
    pub pointer: Color32,
    /// The arc's unlit part.
    pub arc: Color32,
    /// The arc's lit part, from its centre to the value, and a filling fader's slot from the fill's start to the value.
    pub arc_lit: Color32,
    /// The fader's slot.
    pub slot: Color32,
    /// The shadows under the knob and the cap and the slot's shaded edge, before their own opacity.
    pub shadow: Color32,
    /// The slot's lit edge and the shine along the cap, before their own opacity.
    pub light: Color32,
    /// The cap, as its artwork: its rim, the top of its upper face, the bottom of its upper face, the top and the
    /// bottom of its lower face, and its groove. A cap is a physical part, light in every theme.
    pub cap: [Color32; 6],
    /// A disabled knob's and cap's face, drawn flat as a disabled built-in face is.
    pub disabled_fill: Color32,
    /// A disabled knob's ring, pointer and lit arc, and a disabled cap's rim, groove and notches.
    pub disabled_edge: Color32,
}

impl ConsolePalette {
    /// The palette from the theme's colours: the knob takes `surface.sunken`, dark in a dark theme and light in a
    /// light one, so its pointer in `text.normal` and its ring in `text.muted` read on it; the arc and the slot are
    /// `line.frame`, near black in a dark theme and a mid grey in a light one; the lit arc is `status.good.text`;
    /// shadows are `surface.shadow` and lights `bevel.light`. A disabled knob or cap is drawn flat in `state.disabled_fill`
    /// with its edge in `text.disabled`, as a disabled built-in face is.
    pub fn from_theme(colors: &ColorTokens) -> Self {
        let c = crate::style::rgba_color;
        let grey = Color32::from_gray;
        ConsolePalette {
            knob: c(colors.surface.sunken),
            ring: c(colors.text.muted),
            pointer: c(colors.text.normal),
            arc: c(colors.line.frame),
            arc_lit: c(colors.status.good.text),
            slot: c(colors.line.frame),
            shadow: c(colors.surface.shadow).to_opaque(),
            light: c(colors.bevel.light).to_opaque(),
            cap: [grey(34), grey(236), grey(104), grey(214), grey(150), grey(30)],
            disabled_fill: c(colors.state.disabled_fill),
            disabled_edge: c(colors.text.disabled),
        }
    }
}

/// A mixing console's knob and fader, painted in code: see the module's description. Its dial takes over every angle
/// dial (and pan knob) in its scope; its fader takes over sliders with a cap thumb ([`SliderThumb::Cap`]) and leaves
/// other sliders their built-in look.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct ConsoleSkin {
    palette: Option<ConsolePalette>,
}

impl ConsoleSkin {
    /// The console skin with its colours from the theme ([`ConsolePalette::from_theme`]).
    pub fn new() -> Self {
        ConsoleSkin { palette: None }
    }

    /// The console skin in `palette`'s colours, whatever the theme.
    pub fn with_palette(palette: ConsolePalette) -> Self {
        ConsoleSkin { palette: Some(palette) }
    }

    fn palette(&self, cx: &SkinCx<'_>) -> ConsolePalette {
        self.palette.unwrap_or_else(|| cx.with_colors(ConsolePalette::from_theme))
    }
}

impl SkinPainter for ConsoleSkin {
    fn name(&self) -> &str {
        "console"
    }

    fn key(&self) -> u64 {
        let mut hasher = DefaultHasher::new();
        (self.name(), self).hash(&mut hasher);
        hasher.finish()
    }

    fn dial(&self) -> bool {
        true
    }

    fn paint_dial(&self, cx: &SkinCx<'_>, dial: &DialFace) {
        let palette = self.palette(cx);
        let painter = cx.painter();
        let center = dial.center;
        // The arc's outer edge stays inside the dial's square.
        let arc_radius = (dial.radius * KNOB_SHARE + ARC_GAP).min(dial.radius - ARC_WIDTH / 2.0);
        let knob = (arc_radius - ARC_GAP).max(0.0);
        let sweep = dial.sweep.unwrap_or(DEFAULT_SWEEP);
        let arc = |from: f32, to: f32| -> Vec<Pos2> {
            (0..=ARC_POINTS).map(|i| center + clockwise(from + (to - from) * i as f32 / ARC_POINTS as f32) * arc_radius).collect()
        };
        let enabled = dial.state.enabled;
        // A disabled knob is flat in the theme's disabled colours, as a disabled built-in face is, so it reads as
        // disabled even while mixed, with no pointer.
        let (pointer, lit, ring) = if enabled {
            (palette.pointer, palette.arc_lit, palette.ring)
        } else {
            (palette.disabled_edge, palette.disabled_edge, palette.disabled_edge)
        };
        painter.add(Shape::line(arc(-sweep, sweep), Stroke::new(ARC_WIDTH, palette.arc)));
        // The arc lights only along the dial's own sweep; a dial without one points round a full turn.
        if let (Some(share), Some(_)) = (dial.share, dial.sweep) {
            // From where the dial's fill starts; a dial that sets none lights from the centre, as a pan knob does.
            let place = |share: f32| (2.0 * share - 1.0) * sweep;
            let (from, at) = (place(dial.fill_start.unwrap_or(0.5)), place(share));
            painter.add(Shape::line(arc(at.min(from), at.max(from)), Stroke::new(ARC_WIDTH, lit)));
        }
        if enabled {
            painter.circle_filled(center + Vec2::new(0.0, KNOB_DROP), knob, palette.shadow.gamma_multiply_u8(KNOB_SHADOW));
            let face = Rect::from_center_size(center, Vec2::splat(2.0 * knob));
            let [lift, sink] = KNOB_SHADES;
            let (top, bottom) = (palette.knob.lerp_to_gamma(palette.light, lift), palette.knob.lerp_to_gamma(palette.shadow, sink));
            cx.vertical_gradient(face, knob, top, bottom);
        } else {
            painter.circle_filled(center, knob, palette.disabled_fill);
        }
        painter.circle_stroke(center, knob - RING_WIDTH / 2.0, Stroke::new(RING_WIDTH, ring));
        if let Some(direction) = dial.direction {
            let tip = (knob - POINTER_INSET).max(0.0);
            painter.line_segment([center + direction * knob * POINTER_FROM, center + direction * tip], Stroke::new(POINTER_WIDTH, pointer));
        }
    }

    fn slider(&self, thumb: SliderThumb, axis: Axis, standard: Vec2, _tokens: &UiTokens) -> Option<Vec2> {
        // A console fader is vertical; a horizontal cap slider keeps the built-in look.
        (thumb == SliderThumb::Cap && axis == Axis::Y).then(|| Vec2::new((standard.x).clamp(CAP_WIDTH.0, CAP_WIDTH.1), CAP_LENGTH))
    }

    fn paint_slider_track(&self, cx: &SkinCx<'_>, track: &SliderTrack) {
        let palette = self.palette(cx);
        let painter = cx.painter();
        let slot = Rect::from_center_size(track.travel.center(), Vec2::new(SLOT_WIDTH, track.travel.height()));
        painter.rect_filled(slot, SLOT_RADIUS, palette.slot);
        // A slider that fills its track lights the slot from its start (the bottom) to the value, as the knob lights
        // its arc; a disabled one in the disabled edge colour, as the knob's lit arc.
        if track.fill
            && let Some(at) = track.at
        {
            let lit = if track.state.enabled { palette.arc_lit } else { palette.disabled_edge };
            let filled = Rect::from_two_pos(Pos2::new(slot.min.x, at.y), Pos2::new(slot.max.x, track.start.y)).intersect(slot);
            painter.rect_filled(filled, SLOT_RADIUS, lit);
        }
        let [dark, light] = SLOT_EDGES;
        let inset = SLOT_RADIUS / 2.0;
        let hairline = cx.hairline();
        painter.vline(slot.min.x + 0.5, slot.min.y + inset..=slot.max.y - inset, Stroke::new(hairline, palette.shadow.gamma_multiply_u8(dark)));
        painter.vline(
            slot.max.x + 0.5,
            slot.min.y + SLOT_RADIUS..=slot.max.y - SLOT_RADIUS,
            Stroke::new(hairline, palette.light.gamma_multiply_u8(light)),
        );
    }

    fn paint_slider_thumb(&self, cx: &SkinCx<'_>, thumb: &SliderHandle) {
        let palette = self.palette(cx);
        let painter = cx.painter();
        let cap = thumb.rect;
        let y = cap.center().y;
        let [rim, upper_top, upper_bottom, lower_top, lower_bottom, groove] = palette.cap;
        let (half, depth) = CAP_NOTCH;
        let notches = |rim: Color32| {
            for (x, dx) in [(cap.min.x, depth), (cap.max.x, -depth)] {
                painter.add(Shape::convex_polygon(vec![Pos2::new(x, y - half), Pos2::new(x + dx, y), Pos2::new(x, y + half)], rim, Stroke::NONE));
            }
        };
        // A disabled cap is flat, without shadow, shading or shine, as a disabled built-in cap is.
        if !thumb.state.enabled {
            let edge = palette.disabled_edge;
            painter.rect_filled(cap, CAP_RADIUS, edge);
            let face = cap.shrink(1.0);
            painter.rect_filled(face, CAP_RADIUS - 1.0, palette.disabled_fill);
            painter.hline(face.x_range(), y, Stroke::new(CAP_GROOVE, edge));
            notches(edge);
            return;
        }
        let (drop, spread, radius, shadow) = CAP_SHADOW;
        painter.rect_filled(cap.translate(Vec2::new(0.0, drop)).expand(spread), radius, palette.shadow.gamma_multiply_u8(shadow));
        painter.rect_filled(cap, CAP_RADIUS, rim);
        let face = cap.shrink(1.0);
        cx.vertical_gradient(face, CAP_RADIUS - 1.0, upper_top, upper_bottom);
        cx.vertical_gradient(Rect::from_x_y_ranges(face.x_range(), y + 1.0..=face.max.y - 2.0), 0.0, lower_top, lower_bottom);
        painter.hline(face.min.x + 2.0..=face.max.x - 2.0, face.min.y + 1.5, Stroke::new(cx.hairline(), palette.light.gamma_multiply_u8(CAP_SHINE)));
        painter.hline(face.x_range(), y, Stroke::new(CAP_GROOVE, groove));
        notches(rim);
    }
}

/// The screen direction (y down) `degrees` clockwise from 12 o'clock.
fn clockwise(degrees: f32) -> Vec2 {
    let (sin, cos) = degrees.to_radians().sin_cos();
    Vec2::new(sin, -cos)
}
