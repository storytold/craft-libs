//! [`GradientRamp`]: a gradient drawn across a rect over the checkerboard.

use craft_behavior::Axis;
use craft_theme::Srgba;
use craft_ui::choice::SwatchMetrics;
use craft_ui::primitives::{Checker, ContentPainterCx, PaintShape, StrokeWidth, ramp};
use craft_ui::style::{DataColor, StyleColor, StyleCx};
use egui::{Color32, CornerRadius, Mesh, Pos2, Rect, Shape, pos2};

use crate::gradient::stops::half_mix;
use crate::gradient::{GradientStops, Sampler};

/// Even samples added to a stop bar's own, so a custom sampler's curve shows.
const EVEN_SAMPLES: usize = 64;

/// Paint for a gradient: a mesh across a rect, over the checkerboard where it is translucent.
/// The ramp has no edge; craft-draw's `GradientSwatch` draws a swatch's rings and the
/// stop bar its edge.
#[derive(Clone, Copy, Debug)]
pub struct GradientRamp;

impl GradientRamp {
    /// Width to height of a gradient chip, a swatch or a palette cell: wide enough that the ramp reads along it.
    pub const CHIP_ASPECT: (u16, u16) = (16, 9);

    /// The colours to draw `stops` with at the locations a mesh needs: the ends, every stop and
    /// midpoint of both rows, and even steps between, from `sampler`.
    pub fn colors(stops: &GradientStops, sampler: &Sampler) -> Vec<(f32, Srgba)> {
        let mut at = vec![0.0, 1.0];
        at.extend((1..EVEN_SAMPLES).map(|k| k as f32 / EVEN_SAMPLES as f32));
        append_stop_samples(&mut at, stops.color.iter().map(|s| (s.location, s.midpoint)));
        append_stop_samples(&mut at, stops.opacity.iter().map(|s| (s.location, s.midpoint)));
        at.retain(|x| x.is_finite());
        at.iter_mut().for_each(|x| *x = x.clamp(0.0, 1.0));
        at.sort_by(f32::total_cmp);
        at.dedup_by(|a, b| (*a - *b).abs() < 1e-4);
        // The default sampler turns at each half mix, even close to another sample.
        let mut turns = half_mixes(stops.color.iter().map(|s| (s.location, s.midpoint)));
        turns.extend(half_mixes(stops.opacity.iter().map(|s| (s.location, s.midpoint))));
        at.extend(turns.into_iter().filter(|turn| (0.0..=1.0).contains(turn)));
        at.sort_by(f32::total_cmp);
        at.dedup();
        at.into_iter().map(|x| (x, sampler(stops, x))).collect()
    }

    /// Paints `colors` (location 0..=1, sorted) across `rect` with corners of `radius`, straight lines
    /// between them, over the theme's checkerboard where a colour is translucent; the end colours
    /// continue to the rect's ends.
    pub fn paint(cx: &ContentPainterCx<'_>, rect: Rect, radius: CornerRadius, colors: &[(f32, Srgba)]) {
        if colors.is_empty() || rect.width() <= 0.0 || rect.height() <= 0.0 {
            return;
        }
        if colors.iter().any(|(_, c)| c.a < 1.0) {
            cx.checker_with(&Checker::new(), rect, radius);
        }
        cx.ramp(rect, radius, &ramp_stops(colors), Axis::X);
    }

    /// Builds a ramp from the top-left corner of `rect` to its bottom-right corner.
    /// `colors` use the same ordered stops, held ends and premultiplied sRGB as [`Self::paint`].
    /// Returns `None` for invalid geometry or when there are no usable stops.
    pub fn diagonal_mesh(rect: Rect, colors: &[(f32, Srgba)]) -> Option<Mesh> {
        let size = rect.size();
        if !(rect.is_finite() && size.x.is_finite() && size.y.is_finite() && size.x > 0.0 && size.y > 0.0) {
            return None;
        }
        let unit = Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0));
        let strip = ramp(unit, CornerRadius::ZERO, &ramp_stops(colors), Axis::X).into_iter().find_map(|shape| match shape {
            Shape::Mesh(mesh) => Some(mesh),
            _ => None,
        })?;
        let (pairs, _) = strip.vertices.as_chunks::<2>();
        let original: Vec<_> = pairs.iter().map(|[first, _]| (first.pos.x, first.color)).collect();
        let mut marks = original.clone();
        // Include the turn at 1/2 and sample the edges for rounded corners. Leave exact stops
        // and equal-position hard steps in their original order.
        for sample in 1..EVEN_SAMPLES {
            let at = sample as f32 / EVEN_SAMPLES as f32;
            let between = original.windows(2).find_map(|pair| {
                let [a, b] = pair else { return None };
                (a.0 < at && b.0 > at).then_some((*a, *b))
            });
            if let Some((a, b)) = between {
                marks.push((at, a.1.lerp_to_gamma(b.1, (at - a.0) / (b.0 - a.0))));
            }
        }
        marks.sort_by(|a, b| a.0.total_cmp(&b.0));

        let point = |p: Pos2| pos2(rect.left() + p.x * size.x, rect.top() + p.y * size.y);
        let mut mesh = Mesh::default();
        for (at, color) in marks {
            let twice = 2.0 * at;
            let (a, b) = if at <= 0.5 { (pos2(twice, 0.0), pos2(0.0, twice)) } else { (pos2(1.0, twice - 1.0), pos2(twice - 1.0, 1.0)) };
            let base = u32::try_from(mesh.vertices.len()).ok()?;
            let second = base.checked_add(1)?;
            mesh.colored_vertex(point(a), color);
            mesh.colored_vertex(point(b), color);
            if base >= 2 {
                mesh.add_triangle(base - 2, base - 1, base);
                mesh.add_triangle(base - 1, second, base);
            }
        }
        Some(mesh)
    }

    /// The corners and the ring of a gradient chip: the colour swatch's corners and `line.control_edge`.
    pub fn chip_look(cx: &StyleCx<'_>) -> (CornerRadius, StyleColor) {
        (SwatchMetrics::of(cx).radius, cx.color(cx.tokens.color.line.control_edge))
    }

    /// A gradient chip: `colors` across `rect` in corners of `radius`, inside a thin `edge` ring that separates it
    /// from the panel.
    pub fn paint_chip(cx: &ContentPainterCx<'_>, rect: Rect, radius: CornerRadius, colors: &[(f32, Srgba)], edge: StyleColor) {
        Self::paint(cx, rect, radius, colors);
        paint_chip_edge(cx, rect, radius, edge);
    }

    /// A diagonal gradient chip with the same checkerboard and outline as [`Self::paint_chip`].
    pub fn paint_diagonal_chip(cx: &ContentPainterCx<'_>, rect: Rect, radius: CornerRadius, colors: &[(f32, Srgba)], edge: StyleColor) {
        if let Some(mesh) = Self::diagonal_mesh(rect, colors) {
            if colors.iter().any(|(_, color)| color.a < 1.0) {
                cx.checker_with(&Checker::new(), rect, radius);
            }
            cx.mesh_in(rect, radius, mesh);
        }
        paint_chip_edge(cx, rect, radius, edge);
    }
}

fn append_stop_samples(at: &mut Vec<f32>, stops: impl Iterator<Item = (f32, f32)>) {
    let mut stops = stops.peekable();
    while let Some((a, m)) = stops.next() {
        at.push(a);
        if let Some(&(b, _)) = stops.peek() {
            at.push(a + m * (b - a));
        }
    }
}

/// Where each segment of `stops` (location, midpoint) mixes half and half ([`half_mix`]).
fn half_mixes(stops: impl Iterator<Item = (f32, f32)>) -> Vec<f32> {
    let stops: Vec<_> = stops.collect();
    stops.windows(2).filter_map(|pair| if let [(a, m), (b, _)] = pair { Some(a + half_mix(*m) * (b - a)) } else { None }).collect()
}

fn ramp_stops(colors: &[(f32, Srgba)]) -> Vec<(f32, DataColor)> {
    colors.iter().map(|&(at, color)| (at, DataColor::new(Color32::from(color)))).collect()
}

fn paint_chip_edge(cx: &ContentPainterCx<'_>, rect: Rect, radius: CornerRadius, edge: StyleColor) {
    cx.with_draw(|draw| draw.stroke(&PaintShape::Rect(rect, radius), StrokeWidth::Thin, edge));
}
