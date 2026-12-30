//! The fill of a popup window whose surface has no transparency: the corners outside a rounded frame show what the
//! window was cleared to, which is black, unless the frame's fill reaches them.

use super::areas;
use egui::epaint::{ClippedShape, RectShape};
use egui::layers::ShapeIdx;
use egui::{Color32, Context, CornerRadius, LayerId, Rect, Shape, Stroke};
use std::sync::Arc;

/// The maximum inset in points for a rounded fill under a bevel.
const MOST_INSET: f32 = 8.0;

/// Extends the lowest opaque fill that spans the running viewport into the viewport's corners. The fill may start inside
/// the window's edges, equally far from each. Beyond the pixel tolerance, the fill must have rounded corners, as under
/// a rounded bevel. Returns the frame's largest corner radius in viewport points, or `None` if no fill qualifies.
pub(crate) fn fill_corners(ctx: &Context) -> Option<f32> {
    square(ctx, Part::Fill)
}

/// Gives the lowest rounded outline that runs along the running viewport's edges square corners.
pub(crate) fn square_border(ctx: &Context) {
    square(ctx, Part::Border);
}

/// Squares the lowest `part` of the running viewport's frame, and returns the corner radius it had.
fn square(ctx: &Context, part: Part) -> Option<f32> {
    let window = ctx.content_rect();
    let pixel = 1.0 / ctx.pixels_per_point();
    let background = LayerId::background();
    let above = areas::area_order(ctx).into_iter().filter(|layer| *layer != background);
    std::iter::once(background).chain(above).find_map(|layer| {
        let transform = areas::layer_to_screen(ctx, layer);
        let frame = Frame { window: transform.inverse() * window, scale: transform.scaling, pixel, part };
        ctx.graphics_mut(|layers| {
            let list = layers.get_mut(layer)?;
            let at = list.all_entries().position(|entry| frame.in_entry(entry))?;
            let mut radius = None;
            list.mutate_shape(ShapeIdx(at), |entry| radius = frame.square_entry(entry));
            radius
        })
    })
}

/// What of a window's frame to look for.
#[derive(Clone, Copy)]
enum Part {
    /// The opaque fill.
    Fill,
    /// The rounded outline.
    Border,
}

/// The window in shape space, the scale to viewport points, the pixel size in viewport points, and the frame part to find.
#[derive(Clone, Copy)]
struct Frame {
    window: Rect,
    scale: f32,
    pixel: f32,
    part: Part,
}

impl Frame {
    /// The frame in the space the shape of `entry` is given in; `None` where the entry's clip hides a corner of the window.
    /// The clip is in the parent's space and can end up to 0.49 physical pixels inside the window.
    fn inside(self, entry: &ClippedShape) -> Option<Self> {
        let shows = entry.clip_rect.expand(self.pixel * 0.49 / self.scale).contains_rect(self.window);
        let transform = entry.transform_after_tessellation;
        shows.then(|| Frame { window: transform.inverse() * self.window, scale: self.scale * transform.scaling, ..self })
    }

    /// Whether `rect` is the part looked for. The rounding to whole pixels moves the edges of the window and of the rect.
    fn is(self, rect: &RectShape) -> bool {
        let slop = (self.pixel * 1.5).max(1.0);
        let start = (rect.rect.min - self.window.min) * self.scale;
        let end = (self.window.max - rect.rect.max) * self.scale;
        let (least, most) = (start.min(end).min_elem(), start.max(end).max_elem());
        let plain = rect.blur_width == 0.0 && rect.brush.is_none() && rect.angle == 0.0 && least >= -slop;
        plain
            && match self.part {
                Part::Fill => {
                    rect.fill.is_opaque() && most <= MOST_INSET && most - least <= slop && (most <= slop || rect.corner_radius != CornerRadius::ZERO)
                }
                Part::Border => {
                    rect.fill == Color32::TRANSPARENT && !rect.stroke.is_empty() && rect.corner_radius != CornerRadius::ZERO && most <= slop
                }
            }
    }

    /// Whether `entry` shows the part.
    fn in_entry(self, entry: &ClippedShape) -> bool {
        self.inside(entry).is_some_and(|frame| frame.in_shape(&entry.shape))
    }

    /// Whether `shape` is or holds the part.
    fn in_shape(self, shape: &Shape) -> bool {
        match shape {
            Shape::Rect(rect) => self.is(rect),
            Shape::Vec(shapes) => shapes.iter().any(|shape| self.in_shape(shape)),
            Shape::PaintChunk(entries) => entries.iter().any(|entry| self.in_entry(entry)),
            _ => false,
        }
    }

    /// [`Self::square`] for the shape of `entry`.
    fn square_entry(self, entry: &mut ClippedShape) -> Option<f32> {
        self.inside(entry)?.square(&mut entry.shape)
    }

    /// Makes the first such part in `shape` run along the window's edges with square corners. The outline of a fill stays as
    /// it is, in a shape of its own. Returns the largest corner radius of the frame in viewport points, including the
    /// part's inset.
    fn square(self, shape: &mut Shape) -> Option<f32> {
        match shape {
            Shape::Rect(rect) if self.is(rect) => {
                let CornerRadius { nw, ne, sw, se } = rect.corner_radius;
                let radius = f32::from(nw.max(ne).max(sw).max(se)) * self.scale;
                let inset = (rect.rect.min.x - self.window.min.x).max(0.0) * self.scale;
                let mut square = rect.clone();
                square.rect = self.window;
                square.corner_radius = CornerRadius::ZERO;
                *shape = if matches!(self.part, Part::Fill) && !rect.stroke.is_empty() {
                    let mut outline = rect.clone();
                    outline.fill = Color32::TRANSPARENT;
                    square.stroke = Stroke::NONE;
                    Shape::Vec(vec![Shape::Rect(square), Shape::Rect(outline)])
                } else {
                    Shape::Rect(square)
                };
                Some(if radius > 0.0 { radius + inset } else { 0.0 })
            }
            Shape::Vec(shapes) => shapes.iter_mut().find_map(|shape| self.square(shape)),
            Shape::PaintChunk(entries) if entries.iter().any(|entry| self.in_entry(entry)) => {
                Arc::make_mut(entries).iter_mut().find_map(|entry| self.square_entry(entry))
            }
            _ => None,
        }
    }
}

/// The window's fill reaches the window's corners from under a bevel and from inside a chunk, and its border follows. A
/// fill that a clip keeps from the corners, a translucent one and one that does not span the window stay as they are.
#[cfg(feature = "suite")]
#[crate::testing::trial]
fn the_fill_and_the_border_of_a_window_reach_its_corners() {
    use egui::emath::TSTransform;
    use egui::{StrokeKind, Vec2};
    let (side, bevel, line, corner) = (100.0, 4.0, 1.0, 8_u8);
    let (opaque, radius) = (Color32::from_gray(u8::MAX), CornerRadius::same(corner));
    let window = Rect::from_min_size(egui::Pos2::ZERO, Vec2::splat(side));
    let fill = |rect: Rect, color: Color32| Shape::rect_filled(rect, radius, color);
    let border = |rect: Rect| Shape::rect_stroke(rect, radius, Stroke::new(line, opaque), StrokeKind::Inside);
    let chunk = |clip: Rect, shape: Shape| Shape::PaintChunk([ClippedShape::new(clip, shape)].into());
    let scale = TSTransform::from_scaling(2.0);
    let mut scaled_fill = ClippedShape::new(window, fill(scale.inverse() * window, opaque));
    scaled_fill.transform_after_tessellation = scale;
    let scaled_case = "a fill in a scaled chunk";
    let cases = [
        ("a fill", fill(window, opaque), true),
        ("a fill under a bevel", fill(window.shrink(bevel), opaque), true),
        ("a square picture inside the window", Shape::rect_filled(window.shrink(bevel), CornerRadius::ZERO, opaque), false),
        ("a fill in a chunk", chunk(window, Shape::Vec(vec![Shape::Noop, fill(window, opaque)])), true),
        (scaled_case, Shape::PaintChunk([scaled_fill].into()), true),
        ("a fill with a border", Shape::Rect(RectShape::new(window, radius, opaque, Stroke::new(line, opaque), StrokeKind::Inside)), true),
        ("a border", border(window), true),
        ("a border in a chunk", chunk(window, border(window)), true),
        ("a clipped fill", chunk(window.shrink(bevel), fill(window, opaque)), false),
        ("a translucent fill", fill(window, opaque.gamma_multiply(0.5)), false),
        ("a smaller fill", fill(window.shrink(MOST_INSET * 2.0), opaque), false),
        ("a fill below a title row", fill(window.with_min_y(MOST_INSET), opaque), false),
        ("a border of a part of the window", border(window.shrink(bevel)), false),
    ];
    for (what, shape, reaches) in cases {
        let ctx = super::fixture::bare_context();
        let input = egui::RawInput { screen_rect: Some(window), ..egui::RawInput::default() };
        let mut out = ctx.run_ui(input, |ui| {
            ui.ctx().layer_painter(LayerId::background()).add(shape.clone());
            let found = fill_corners(ui.ctx());
            assert_eq!(found.is_some_and(|found| found >= f32::from(radius.nw)), reaches && what.contains("fill"), "{what}: {found:?}");
            let rounded_border = square(ui.ctx(), Part::Border);
            assert_eq!(rounded_border, (reaches && what.contains("border")).then_some(f32::from(radius.nw)), "{what}");
            if what == scaled_case {
                assert_eq!(found, Some(f32::from(radius.nw) * 2.0), "{what}");
            }
        });
        out.textures_delta.clear();
        let mut painted = Vec::new();
        for entry in out.shapes {
            super::fixture::flatten(entry, 1.0, egui::epaint::TessellationOptions::default(), &mut painted);
        }
        let square = |shape: &Shape| matches!(shape, Shape::Rect(rect) if rect.rect == window && rect.corner_radius == CornerRadius::ZERO);
        assert_eq!(painted.iter().any(|(shape, _)| square(shape)), reaches, "{what}");
    }
}
