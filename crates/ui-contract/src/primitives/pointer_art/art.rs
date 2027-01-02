//! A painted pointer's art as data: marks in points around the hotspot, drawn either on the ghost painter or into the
//! image a window shows as its cursor. Both come from the one list; painted solids use a bounded raster density.

use crate::primitives::SvgIcon;
use crate::runtime::cursor::{CursorArt, CursorBitmap, MAX_SIDE};
use crate::runtime::egui::memory::Service;
use craft_svg::tree::draw::tiny_skia;
use egui::{Color32, Mesh, Painter, Pos2, Rect, Shape, Stroke, Vec2};
use std::cell::OnceCell;
use std::sync::Arc;

/// How far past a mark's geometry its antialiasing reaches, in device pixels.
const FRINGE_PX: f32 = 1.0;
/// The longest painted raster side before edge rounding, leaving room below `MAX_SIDE`.
const MAX_PAINT_SIDE: f32 = 512.0;
/// The middle of a raster pixel, where a painted solid's raster has the hotspot.
const RASTER_ORIGIN: Pos2 = Pos2::new(0.5, 0.5);
/// How many painted solids a context keeps rasterized: the halo and the mark of two pointers, so the open and the closed
/// hand, or one pointer on displays of two densities, are kept together.
const KEPT_RASTERS: usize = 4;
/// The widest icon, in device pixels, that is drawn to find out where it has ink.
const MAX_MEASURED_SIDE: f32 = 1024.0;

/// One mark, in points from the hotspot.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Mark {
    /// A straight line with square-cut ends.
    Line(Vec2, Vec2, Stroke),
    /// An axis-aligned line whose position and width round to whole device pixels, so a thin stroke is never split
    /// across two pixel columns; a slanted one is drawn along its longer axis.
    Rule(Vec2, Vec2, Stroke),
    /// A circle's outline.
    Ring(Vec2, f32, Stroke),
    /// A rectangle's outline, centred on its edges.
    Frame(Rect, Stroke),
    /// A filled circle.
    Disc(Vec2, f32, Color32),
    /// A filled rectangle.
    Block(Rect, Color32),
    /// A filled convex polygon with its outline.
    Polygon(Vec<Vec2>, Color32, Stroke),
    /// A filled polygon that need not be convex, with the triangles that cover it as indices into its points. It is filled
    /// in one piece, so no seam shows where the triangles meet; a line drawn over its edge smooths it.
    Fill(Vec<Vec2>, &'static [[usize; 3]], Color32),
    /// A line through the points, closed when the flag is set.
    Path(Vec<Vec2>, bool, Stroke),
    /// Closed outlines filled as one shape, less the closed outlines of the second list: the color is laid once where
    /// outlines overlap, so a translucent one is even.
    Solid(Vec<Outline>, Vec<Outline>, Color32),
    /// Paint a group everywhere except the given rectangle, so later translucent marks can use that space.
    Cutout(Art, Rect),
    /// A catalog icon in a colour, centred in a square.
    Icon(Rect, SvgIcon, Color32),
}

/// The points of a closed outline that does not cross itself.
pub(crate) type Outline = Vec<Vec2>;

impl Mark {
    /// The mark `factor` times its size about the hotspot, its lines included.
    fn scaled(self, factor: f32) -> Self {
        let line = |stroke: Stroke| Stroke::new(stroke.width * factor, stroke.color);
        let rect = |rect: Rect| Rect::from_min_max((rect.min.to_vec2() * factor).to_pos2(), (rect.max.to_vec2() * factor).to_pos2());
        let points = |points: Vec<Vec2>| points.into_iter().map(|p| p * factor).collect();
        let outlines = |outlines: Vec<Outline>| outlines.into_iter().map(points).collect();
        match self {
            Mark::Line(a, b, stroke) => Mark::Line(a * factor, b * factor, line(stroke)),
            Mark::Rule(a, b, stroke) => Mark::Rule(a * factor, b * factor, line(stroke)),
            Mark::Ring(centre, radius, stroke) => Mark::Ring(centre * factor, radius * factor, line(stroke)),
            Mark::Frame(r, stroke) => Mark::Frame(rect(r), line(stroke)),
            Mark::Disc(centre, radius, color) => Mark::Disc(centre * factor, radius * factor, color),
            Mark::Block(r, color) => Mark::Block(rect(r), color),
            Mark::Polygon(p, fill, stroke) => Mark::Polygon(points(p), fill, line(stroke)),
            Mark::Fill(p, triangles, color) => Mark::Fill(points(p), triangles, color),
            Mark::Path(p, closed, stroke) => Mark::Path(points(p), closed, line(stroke)),
            Mark::Solid(shape, cuts, color) => Mark::Solid(outlines(shape), outlines(cuts), color),
            Mark::Cutout(art, hole) => Mark::Cutout(art.scaled(factor), rect(hole)),
            Mark::Icon(r, icon, color) => Mark::Icon(rect(r), icon.scaled(factor), color),
        }
    }

    /// The mark moved by `by`.
    fn moved(self, by: Vec2) -> Self {
        let points = |points: Vec<Vec2>| points.into_iter().map(|p| p + by).collect();
        let outlines = |outlines: Vec<Outline>| outlines.into_iter().map(points).collect();
        match self {
            Mark::Line(a, b, stroke) => Mark::Line(a + by, b + by, stroke),
            Mark::Rule(a, b, stroke) => Mark::Rule(a + by, b + by, stroke),
            Mark::Ring(centre, radius, stroke) => Mark::Ring(centre + by, radius, stroke),
            Mark::Frame(r, stroke) => Mark::Frame(r.translate(by), stroke),
            Mark::Disc(centre, radius, color) => Mark::Disc(centre + by, radius, color),
            Mark::Block(r, color) => Mark::Block(r.translate(by), color),
            Mark::Polygon(p, fill, stroke) => Mark::Polygon(points(p), fill, stroke),
            Mark::Fill(p, triangles, color) => Mark::Fill(points(p), triangles, color),
            Mark::Path(p, closed, stroke) => Mark::Path(points(p), closed, stroke),
            Mark::Solid(shape, cuts, color) => Mark::Solid(outlines(shape), outlines(cuts), color),
            Mark::Cutout(art, hole) => Mark::Cutout(art.moved(by), hole.translate(by)),
            Mark::Icon(r, icon, color) => Mark::Icon(r.translate(by), icon, color),
        }
    }

    /// The rect the mark covers, its line included.
    fn bounds(&self) -> Rect {
        let around =
            |points: &[Vec2], stroke: &Stroke| Rect::from_points(&points.iter().map(|p| p.to_pos2()).collect::<Vec<_>>()).expand(stroke.width / 2.0);
        match self {
            Mark::Line(a, b, stroke) => around(&[*a, *b], stroke),
            // A point of room covers the rounding of the edges at any scale from one up.
            Mark::Rule(a, b, stroke) => around(&[*a, *b], stroke).expand(1.0),
            Mark::Ring(centre, radius, stroke) => Rect::from_center_size(centre.to_pos2(), Vec2::splat(2.0 * radius + stroke.width)),
            Mark::Frame(rect, stroke) => rect.expand(stroke.width / 2.0),
            Mark::Disc(centre, radius, _) => Rect::from_center_size(centre.to_pos2(), Vec2::splat(2.0 * radius)),
            Mark::Block(rect, ..) | Mark::Icon(rect, ..) => *rect,
            Mark::Fill(points, ..) => around(points, &Stroke::NONE),
            Mark::Polygon(points, _, stroke) => around(points, stroke).union(miter_tips(points, true, stroke.width)),
            Mark::Path(points, closed, stroke) => around(points, stroke).union(miter_tips(points, *closed, stroke.width)),
            Mark::Solid(shape, ..) => around(&shape.concat(), &Stroke::NONE),
            Mark::Cutout(art, _) => art.bounds().unwrap_or(Rect::NOTHING),
        }
    }
}

/// The rect of the outer points of the corners of a line `width` wide through `points`, as [`stroke_path`] draws them: a
/// sharp corner reaches farther out than half the width, and one past the miter limit is cut flat.
/// [`Rect::NOTHING`] for a line with no such corner.
fn miter_tips(points: &[Vec2], closed: bool, width: f32) -> Rect {
    // An edge with no length has no direction and makes no corner.
    let mut corners = points.to_vec();
    corners.dedup();
    if closed && corners.len() > 1 && corners.first() == corners.last() {
        corners.pop();
    }
    let count = corners.len();
    let limit = tiny_skia::Stroke::default().miter_limit;
    let inner = if closed { 0..count } else { 1..count.saturating_sub(1) };
    let mut tips = Rect::NOTHING;
    for at in inner.filter(|_| count > 2) {
        let (before, corner, after) = (corners[(at + count - 1) % count], corners[at], corners[(at + 1) % count]);
        let out = (corner - before).normalized() - (after - corner).normalized();
        // The sine of half the angle between the two edges.
        let half_sine = (1.0 - out.length_sq() / 4.0).max(0.0).sqrt();
        if half_sine * limit >= 1.0 {
            tips.extend_with((corner + out.normalized() * (width / 2.0 / half_sine)).to_pos2());
        }
    }
    tips
}

/// A pointer's marks, drawn in order.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Art {
    marks: Vec<Mark>,
}

impl<const N: usize> From<[Mark; N]> for Art {
    fn from(marks: [Mark; N]) -> Self {
        Self { marks: Vec::from(marks) }
    }
}

impl Art {
    /// Adds `mark` above the marks so far.
    pub(crate) fn push(&mut self, mark: Mark) {
        self.marks.push(mark);
    }

    /// The art with the marks of `above` drawn over it.
    pub(crate) fn under(mut self, above: Art) -> Self {
        self.marks.extend(above.marks);
        self
    }

    /// The art `factor` times its size about the hotspot; the art unchanged for a factor of one.
    pub(crate) fn scaled(self, factor: f32) -> Self {
        if factor == 1.0 {
            return self;
        }
        Art { marks: self.marks.into_iter().map(|mark| mark.scaled(factor)).collect() }
    }

    /// The art moved by `by`.
    pub(crate) fn moved(self, by: Vec2) -> Self {
        Art { marks: self.marks.into_iter().map(|mark| mark.moved(by)).collect() }
    }

    /// The rect the marks cover, around the hotspot at the origin; `None` for art with no marks.
    pub(crate) fn bounds(&self) -> Option<Rect> {
        self.marks.iter().map(Mark::bounds).reduce(|a, b| a.union(b))
    }

    /// The rect the marks other than icons cover, [`Rect::NOTHING`] without any, and the icons with their boxes. The marks
    /// of a cutout count as marks of the art.
    fn parts(&self) -> (Rect, Vec<(Rect, &SvgIcon)>) {
        let (mut rest, mut icons) = (Rect::NOTHING, Vec::new());
        for mark in &self.marks {
            match mark {
                Mark::Icon(rect, icon, _) => icons.push((*rect, icon)),
                Mark::Cutout(art, _) => {
                    let (inner, inner_icons) = art.parts();
                    rest = rest.union(inner);
                    icons.extend(inner_icons);
                }
                _ => rest = rest.union(mark.bounds()),
            }
        }
        (rest, icons)
    }

    /// How many pixels an image needs on each side of the hotspot's pixel when an icon counts with the pixels it draws. An
    /// icon wider than [`MAX_MEASURED_SIDE`] pixels counts with its whole box. `None` for art that draws nothing. Once the
    /// answer is over `limit` no further icon is drawn to measure it.
    fn inked_half(&self, masks: &mut Masks, limit: f32) -> Option<f32> {
        let scale = masks.scale;
        let (rest, icons) = self.parts();
        let (measured, whole): (Vec<_>, Vec<_>) = icons.into_iter().partition(|(rect, _)| masks.pixels(*rect) <= MAX_MEASURED_SIDE);
        let rest = whole.iter().fold(rest, |all, (rect, _)| all.union(*rect));
        let mut half = (!rest.is_negative()).then(|| half_of(rest, scale));
        for (rect, icon) in measured {
            if half.is_some_and(|half| half > limit) {
                break;
            }
            if let Some(ink) = masks.of(rect, icon).half(rect, scale) {
                half = Some(half.unwrap_or(0.0).max(ink));
            }
        }
        half
    }

    /// Paints the art with solid hotspots centered on the display pixel at `at`, bounding the raster size at one shared
    /// density from all solids' bounds.
    pub(crate) fn paint(&self, painter: &Painter, at: Pos2) {
        let bounds = self.marks.iter().filter(|mark| matches!(mark, Mark::Solid(..))).map(Mark::bounds).reduce(|a, b| a.union(b));
        let ppp = painter.pixels_per_point().min(bounds.map_or(f32::INFINITY, |bounds| MAX_PAINT_SIDE / bounds.size().max_elem()));
        let path = |points: &[Vec2]| points.iter().map(|p| at + *p).collect::<Vec<_>>();
        for mark in &self.marks {
            match mark {
                Mark::Line(a, b, stroke) => {
                    painter.line_segment([at + *a, at + *b], *stroke);
                }
                Mark::Rule(a, b, stroke) => {
                    // Round to the painter's physical pixels, as egui rounds a pixel-aligned shape.
                    let ppp = painter.pixels_per_point();
                    if ppp.is_finite() && ppp > 0.0 && stroke.width > 0.0 && stroke.color.a() > 0 {
                        let scaled = |p: &Vec2| Pos2::new((at.x + p.x) * ppp, (at.y + p.y) * ppp);
                        let device = snapped_rule(scaled(a), scaled(b), stroke.width * ppp);
                        let back = |p: Pos2| Pos2::new(p.x / ppp, p.y / ppp);
                        let rect = Rect::from_min_max(back(device.min), back(device.max));
                        painter.rect_filled(rect, 0.0, stroke.color);
                    }
                }
                Mark::Ring(centre, radius, stroke) => {
                    painter.circle_stroke(at + *centre, *radius, *stroke);
                }
                Mark::Frame(rect, stroke) => {
                    painter.rect_stroke(rect.translate(at.to_vec2()), 0.0, *stroke, egui::StrokeKind::Middle);
                }
                Mark::Disc(centre, radius, color) => {
                    painter.circle_filled(at + *centre, *radius, *color);
                }
                Mark::Block(rect, color) => {
                    painter.rect_filled(rect.translate(at.to_vec2()), 0.0, *color);
                }
                Mark::Polygon(points, fill, stroke) => {
                    painter.add(Shape::convex_polygon(path(points), *fill, *stroke));
                }
                Mark::Fill(points, triangles, color) => {
                    let mut mesh = Mesh::default();
                    for at in path(points) {
                        mesh.colored_vertex(at, *color);
                    }
                    mesh.indices = triangles.iter().flatten().map(|&i| i as u32).collect();
                    painter.add(mesh);
                }
                Mark::Path(points, closed, stroke) => {
                    painter.add(if *closed { Shape::closed_line(path(points), *stroke) } else { Shape::line(path(points), *stroke) });
                }
                Mark::Solid(shape, cuts, color) => {
                    if ppp.is_finite()
                        && ppp > 0.0
                        && let Some(mut mesh) = Service::<Rasters>::run(painter.ctx(), |rasters| rasters.mesh(shape, cuts, *color, ppp))
                    {
                        // Place the raster origin on the center of the hotspot's display pixel.
                        let display_ppp = painter.pixels_per_point();
                        let hotspot = Pos2::new((at.x * display_ppp).floor() + 0.5, (at.y * display_ppp).floor() + 0.5) / display_ppp;
                        mesh.translate(hotspot - RASTER_ORIGIN / ppp);
                        painter.add(mesh);
                    }
                }
                Mark::Cutout(art, hole) => {
                    let bounds = painter.clip_rect();
                    let hole = hole.translate(at.to_vec2()).intersect(bounds);
                    if hole.is_positive() {
                        // Four disjoint clips keep the art outside the badge, including at its corners.
                        let [l, t, r, b] = [bounds.min.x, bounds.min.y, bounds.max.x, bounds.max.y];
                        let [x0, y0, x1, y1] = [hole.min.x, hole.min.y, hole.max.x, hole.max.y];
                        for clip in [
                            Rect::from_min_max(Pos2::new(l, t), Pos2::new(x0, b)),
                            Rect::from_min_max(Pos2::new(x1, t), Pos2::new(r, b)),
                            Rect::from_min_max(Pos2::new(x0, t), Pos2::new(x1, y0)),
                            Rect::from_min_max(Pos2::new(x0, y1), Pos2::new(x1, b)),
                        ] {
                            if clip.is_positive() {
                                art.paint(&painter.with_clip_rect(clip), at);
                            }
                        }
                    } else {
                        art.paint(painter, at);
                    }
                }
                Mark::Icon(rect, icon, color) => icon.paint(painter, rect.translate(at.to_vec2()), *color),
            }
        }
    }

    /// The art as a cursor image at `scale` device pixels per point, its hotspot on the centre pixel of an odd square;
    /// `None` for art with no marks, with a size that is not finite, or wider than `max_side` pixels. Where the boxes of
    /// the icons are too wide, the image is as wide as what they draw needs. The size is checked before the image is
    /// allocated.
    fn rasterise_art(&self, scale: f32, max_side: u16) -> Option<CursorBitmap> {
        if !scale.is_finite() || scale <= 0.0 {
            return None;
        }
        let limit = f32::from(max_side.saturating_sub(1) / 2);
        let mut masks = Masks { scale, kept: Vec::new() };
        let mut half = half_of(self.bounds()?, scale);
        if half.is_finite() && half > limit {
            half = self.inked_half(&mut masks, limit)?;
        }
        if !half.is_finite() || half > limit {
            return None;
        }
        let hot = half as u16;
        let side = hot * 2 + 1;
        let mut pixmap = tiny_skia::Pixmap::new(u32::from(side), u32::from(side))?;
        // Point (0, 0) lands on the centre of the hotspot pixel.
        let origin = f32::from(hot) + 0.5;
        let transform = tiny_skia::Transform::from_row(scale, 0.0, 0.0, scale, origin, origin);
        for mark in &self.marks {
            draw(&mut pixmap, mark, transform, &mut masks, origin);
        }
        let rgba: Vec<u8> = pixmap
            .pixels()
            .iter()
            .flat_map(|p| {
                let c = p.demultiply();
                [c.red(), c.green(), c.blue(), c.alpha()]
            })
            .collect();
        Some(CursorBitmap { rgba: Arc::from(rgba), size: [side, side], hotspot: [hot, hot] })
    }
}

/// How many pixels an image needs on each side of the hotspot's pixel for geometry that covers `bounds` at `scale`, its
/// antialiasing included.
fn half_of(bounds: Rect, scale: f32) -> f32 {
    let reach = [bounds.min.x, bounds.min.y, bounds.max.x, bounds.max.y].into_iter().map(f32::abs).fold(0.0, f32::max);
    (reach * scale + FRINGE_PX).ceil()
}

/// The icons of one art drawn at `scale` device pixels per point. An icon the art repeats, as a halo does, is drawn once.
struct Masks {
    scale: f32,
    kept: Vec<IconMask>,
}

struct IconMask {
    icon: SvgIcon,
    /// The side the icon was asked for, in whole pixels.
    px: f32,
    image: egui::ColorImage,
    /// The first and the last column and row of the image with ink, once they were asked for.
    ink: OnceCell<Option<[i64; 4]>>,
}

impl Masks {
    /// The side in whole pixels of an icon in `rect`.
    fn pixels(&self, rect: Rect) -> f32 {
        (rect.width().min(rect.height()) * self.scale).round()
    }

    /// The mask of `icon` in `rect`.
    fn of(&mut self, rect: Rect, icon: &SvgIcon) -> &IconMask {
        let px = self.pixels(rect);
        let known = self.kept.iter().position(|mask| mask.px == px && mask.icon == *icon);
        let at = known.unwrap_or_else(|| {
            let image = icon.mask(rect.width().min(rect.height()), self.scale);
            self.kept.push(IconMask { icon: icon.clone(), px, image, ink: OnceCell::new() });
            self.kept.len() - 1
        });
        &self.kept[at]
    }
}

impl IconMask {
    /// How many pixels an image needs on each side of the hotspot's pixel for the pixels the mask draws in `rect` at
    /// `scale`; `None` for a mask that draws nothing.
    fn half(&self, rect: Rect, scale: f32) -> Option<f32> {
        let [first_x, first_y, last_x, last_y] = (*self.ink.get_or_init(|| ink_of(&self.image)))?;
        let [left, top] = icon_corner(rect, self.image.size, scale);
        [left + first_x, top + first_y, left + last_x, top + last_y].into_iter().map(|at| at.abs() as f32).reduce(f32::max)
    }
}

/// The first column and row and the last column and row of `mask` with a pixel that is not fully transparent; `None` when
/// all are.
fn ink_of(mask: &egui::ColorImage) -> Option<[i64; 4]> {
    let width = mask.size[0].max(1);
    let inked = mask.pixels.iter().enumerate().filter(|(_, pixel)| pixel.a() > 0);
    let cells = inked.map(|(at, _)| ((at % width) as i64, (at / width) as i64));
    cells.map(|(x, y)| [x, y, x, y]).reduce(|a, b| [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])])
}

/// How many pixels right of and below the hotspot's pixel the first pixel of an icon's mask of `size` lies, for an icon
/// centred in `rect`: on whole pixels, centred as the painted icon is, and the same in an image of any size.
fn icon_corner(rect: Rect, [w, h]: [usize; 2], scale: f32) -> [i64; 2] {
    let first = |middle: f32, pixels: usize| {
        let exact = middle * scale - pixels as f32 / 2.0 + 0.5;
        // The product of a place on a half pixel can miss it by 1/32768 pixel; steps of 1/4096 put it back there.
        ((exact * 4096.0).round() / 4096.0 + 0.5).floor() as i64
    };
    [first(rect.center().x, w), first(rect.center().y, h)]
}

/// The painted solids a context drew last, by shape, cuts, color and raster density, the most recent one last: a pointer
/// that only moves is not rasterized again.
#[derive(Default)]
struct Rasters {
    kept: Vec<Raster>,
    /// How many were rasterized so far.
    #[cfg(feature = "testing")]
    builds: u64,
}

/// A painted solid and its mesh, in points from the corner of the raster pixel the hotspot lies in.
struct Raster {
    shape: Vec<Outline>,
    cuts: Vec<Outline>,
    color: Color32,
    pixels_per_point: f32,
    mesh: Mesh,
}

impl Rasters {
    /// The mesh of `shape` less `cuts` in `color` at `pixels_per_point`, rasterized when none of the kept ones is of the
    /// same; the least recent one makes room past [`KEPT_RASTERS`]. `None`, and nothing kept, where [`Coverage::of`] has
    /// none.
    fn mesh(&mut self, shape: &[Outline], cuts: &[Outline], color: Color32, pixels_per_point: f32) -> Option<Mesh> {
        let same = |kept: &Raster| kept.pixels_per_point == pixels_per_point && kept.color == color && kept.shape == shape && kept.cuts == cuts;
        let raster = match self.kept.iter().position(same) {
            Some(at) => self.kept.remove(at),
            None => {
                #[cfg(feature = "testing")]
                {
                    self.builds += 1;
                }
                let mesh = Coverage::of(shape, cuts, pixels_per_point, RASTER_ORIGIN)?.mesh(color, pixels_per_point);
                if self.kept.len() >= KEPT_RASTERS {
                    self.kept.remove(0);
                }
                Raster { shape: shape.to_vec(), cuts: cuts.to_vec(), color, pixels_per_point, mesh }
            }
        };
        let mesh = raster.mesh.clone();
        self.kept.push(raster);
        Some(mesh)
    }
}

/// How many painted solids `ctx` has rasterized: a pass rasterizes one only when its shape, its color or the raster
/// density differs from those of every solid the context keeps.
#[cfg(feature = "testing")]
#[doc(hidden)]
pub fn raster_builds(ctx: &egui::Context) -> u64 {
    Service::<Rasters>::run(ctx, |rasters| rasters.builds)
}

/// How much of each raster pixel a shape covers, from 0 to 255, row by row from the pixel at `min`.
struct Coverage {
    min: [i64; 2],
    size: [usize; 2],
    alpha: Vec<u8>,
}

impl Coverage {
    /// The coverage of `shape` filled as one shape, less `cuts`, at `scale` raster pixels per point with point (0, 0) at
    /// the raster position `origin`. `None` for no outline, a position or size that is not finite, or a side over
    /// [`MAX_SIDE`] pixels; the side is checked before anything is allocated.
    fn of(shape: &[Outline], cuts: &[Outline], scale: f32, origin: Pos2) -> Option<Self> {
        let device = shape.iter().flatten().map(|p| origin + *p * scale);
        let bounds = device.fold(Rect::NOTHING, |bounds, p| bounds.union(Rect::from_min_max(p, p)));
        let (min, max) = (bounds.min.floor(), bounds.max.ceil());
        let side = max - min;
        if !min.is_finite() || !side.is_finite() || side.min_elem() < 1.0 || side.max_elem() > f32::from(MAX_SIDE) {
            return None;
        }
        // Subtract before averaging so a cut beside a shape does not reduce its coverage.
        // Keep the finer masks within the same side limit as the output mask.
        let samples = if cuts.is_empty() { 1 } else { (f32::from(MAX_SIDE) / side.max_elem()).floor().clamp(1.0, 4.0) as usize };
        let [width, height] = [side.x as usize, side.y as usize];
        let fine = samples as f32;
        let transform = tiny_skia::Transform::from_row(scale * fine, 0.0, 0.0, scale * fine, (origin.x - min.x) * fine, (origin.y - min.y) * fine);
        let filled = |outlines: &[Outline]| {
            let mut mask = tiny_skia::Mask::new((width * samples) as u32, (height * samples) as u32)?;
            if let Some(path) = union_path(outlines) {
                mask.fill_path(&path, tiny_skia::FillRule::Winding, true, transform);
            }
            Some(mask.take())
        };
        let mut alpha = filled(shape)?;
        if !cuts.is_empty() {
            for (alpha, cut) in alpha.iter_mut().zip(filled(cuts)?) {
                *alpha = alpha.saturating_sub(cut);
            }
        }
        if samples > 1 {
            let mut averaged = vec![0; width * height];
            let count = (samples * samples) as u32;
            for (y, row) in averaged.chunks_mut(width).enumerate() {
                for (x, pixel) in row.iter_mut().enumerate() {
                    let sum: u32 = (0..samples)
                        .flat_map(|dy| {
                            let start = ((y * samples + dy) * width + x) * samples;
                            alpha[start..start + samples].iter().copied().map(u32::from)
                        })
                        .sum();
                    *pixel = ((sum + count / 2) / count) as u8;
                }
            }
            alpha = averaged;
        }
        Some(Coverage { min: [min.x as i64, min.y as i64], size: [width, height], alpha })
    }

    /// The covered pixels in `color` as rects on whole raster pixels, one for each run of equal pixels in a row.
    fn mesh(&self, color: Color32, pixels_per_point: f32) -> egui::Mesh {
        let mut mesh = egui::Mesh::default();
        for (row, pixels) in self.alpha.chunks(self.size[0]).enumerate() {
            let top = (self.min[1] + row as i64) as f32;
            let mut left = self.min[0] as f32;
            for run in pixels.chunk_by(|a, b| a == b) {
                let right = left + run.len() as f32;
                if let Some(&alpha) = run.first()
                    && alpha > 0
                {
                    let rect = Rect::from_min_max(Pos2::new(left, top) / pixels_per_point, Pos2::new(right, top + 1.0) / pixels_per_point);
                    mesh.add_colored_rect(rect, color.gamma_multiply_u8(alpha));
                }
                left = right;
            }
        }
        mesh
    }
}

/// `outlines` as one path whose winding fill is their union: every outline runs the same way round.
fn union_path(outlines: &[Outline]) -> Option<tiny_skia::Path> {
    let mut builder = tiny_skia::PathBuilder::new();
    for outline in outlines {
        let corner = |i: usize| outline[i % outline.len()] - outline[0];
        let area: f32 = (0..outline.len()).map(|i| corner(i).x * corner(i + 1).y - corner(i + 1).x * corner(i).y).sum();
        let mut points: Vec<Vec2> = outline.clone();
        if area < 0.0 {
            points.reverse();
        }
        if let Some(path) = polyline(&points, true) {
            builder.push_path(&path);
        }
    }
    builder.finish()
}

fn paint_of(color: Color32) -> tiny_skia::Paint<'static> {
    let [r, g, b, a] = color.to_srgba_unmultiplied();
    let mut paint = tiny_skia::Paint { anti_alias: true, ..tiny_skia::Paint::default() };
    paint.set_color_rgba8(r, g, b, a);
    paint
}

fn stroke_path(pixmap: &mut tiny_skia::Pixmap, path: Option<tiny_skia::Path>, stroke: Stroke, transform: tiny_skia::Transform) {
    if let Some(path) = path
        && stroke.width > 0.0
        && stroke.color.a() > 0
    {
        let line = tiny_skia::Stroke { width: stroke.width, ..tiny_skia::Stroke::default() };
        pixmap.stroke_path(&path, &paint_of(stroke.color), &line, transform, None);
    }
}

fn fill_path(pixmap: &mut tiny_skia::Pixmap, path: Option<tiny_skia::Path>, color: Color32, transform: tiny_skia::Transform) {
    if let Some(path) = path
        && color.a() > 0
    {
        pixmap.fill_path(&path, &paint_of(color), tiny_skia::FillRule::Winding, transform, None);
    }
}

fn polyline(points: &[Vec2], closed: bool) -> Option<tiny_skia::Path> {
    let (first, rest) = points.split_first()?;
    let mut builder = tiny_skia::PathBuilder::new();
    builder.move_to(first.x, first.y);
    for p in rest {
        builder.line_to(p.x, p.y);
    }
    if closed {
        builder.close();
    }
    builder.finish()
}

fn rect_path(rect: Rect) -> Option<tiny_skia::Path> {
    tiny_skia::Rect::from_ltrb(rect.min.x, rect.min.y, rect.max.x, rect.max.y).map(tiny_skia::PathBuilder::from_rect)
}

/// `width` device pixels as the nearest odd whole number, at least one: a rule of odd width is centred on a pixel, so
/// rules of different widths on one line (a stem and its halo) share one centre and the halo is even on both sides.
fn odd_pixels(width: f32) -> f32 {
    ((width - 1.0) / 2.0).round().max(0.0) * 2.0 + 1.0
}

/// The rect of a rule from `a` to `b` of `width`, all in device pixels, with every edge on a whole pixel and an odd
/// number of pixels wide, centred on the pixel its centre line falls in. The rule runs along the axis its ends differ
/// most on.
fn snapped_rule(a: Pos2, b: Pos2, width: f32) -> Rect {
    let width = odd_pixels(width);
    if (a.x - b.x).abs() <= (a.y - b.y).abs() {
        let left = ((a.x + b.x) / 2.0).floor() + 0.5 - width / 2.0;
        Rect::from_min_max(Pos2::new(left, a.y.min(b.y).round()), Pos2::new(left + width, a.y.max(b.y).round()))
    } else {
        let top = ((a.y + b.y) / 2.0).floor() + 0.5 - width / 2.0;
        Rect::from_min_max(Pos2::new(a.x.min(b.x).round(), top), Pos2::new(a.x.max(b.x).round(), top + width))
    }
}

/// Draws `mark` at the scale of `masks` with the hotspot at `origin`, the middle of a pixel, on both axes.
fn draw(pixmap: &mut tiny_skia::Pixmap, mark: &Mark, transform: tiny_skia::Transform, masks: &mut Masks, origin: f32) {
    let scale = masks.scale;
    match mark {
        Mark::Line(a, b, stroke) => stroke_path(pixmap, polyline(&[*a, *b], false), *stroke, transform),
        Mark::Rule(a, b, stroke) => {
            if stroke.width > 0.0 && stroke.color.a() > 0 {
                let device = |p: &Vec2| Pos2::new(origin + p.x * scale, origin + p.y * scale);
                let rect = snapped_rule(device(a), device(b), stroke.width * scale);
                fill_path(pixmap, rect_path(rect), stroke.color, tiny_skia::Transform::identity());
            }
        }
        Mark::Ring(centre, radius, stroke) => {
            stroke_path(pixmap, tiny_skia::PathBuilder::from_circle(centre.x, centre.y, *radius), *stroke, transform)
        }
        Mark::Frame(rect, stroke) => stroke_path(pixmap, rect_path(*rect), *stroke, transform),
        Mark::Disc(centre, radius, color) => fill_path(pixmap, tiny_skia::PathBuilder::from_circle(centre.x, centre.y, *radius), *color, transform),
        Mark::Block(rect, color) => fill_path(pixmap, rect_path(*rect), *color, transform),
        Mark::Polygon(points, fill, stroke) => {
            fill_path(pixmap, polyline(points, true), *fill, transform);
            stroke_path(pixmap, polyline(points, true), *stroke, transform);
        }
        Mark::Fill(points, _, color) => fill_path(pixmap, polyline(points, true), *color, transform),
        Mark::Path(points, closed, stroke) => stroke_path(pixmap, polyline(points, *closed), *stroke, transform),
        Mark::Icon(rect, icon, color) => {
            let mask = &masks.of(*rect, icon).image;
            let corner = icon_corner(*rect, mask.size, scale).map(|at| origin.floor() as i64 + at);
            composite(pixmap, mask.size, |at| mask.pixels[at].a(), corner, *color);
        }
        Mark::Cutout(art, hole) => draw_cutout(pixmap, art, *hole, transform, masks, origin),
        Mark::Solid(shape, cuts, color) => {
            if let Some(coverage) = Coverage::of(shape, cuts, scale, Pos2::new(origin, origin)) {
                composite(pixmap, coverage.size, |at| coverage.alpha[at], coverage.min, *color);
            }
        }
    }
}

/// Draw the group to a layer, then composite it only outside the badge rectangle.
fn draw_cutout(pixmap: &mut tiny_skia::Pixmap, art: &Art, hole: Rect, transform: tiny_skia::Transform, masks: &mut Masks, origin: f32) {
    let scale = masks.scale;
    let (width, height) = (pixmap.width(), pixmap.height());
    let bounds = Rect::from_min_max(Pos2::ZERO, Pos2::new(width as f32, height as f32));
    let device = |point: Pos2| (point.to_vec2() * scale + Vec2::splat(origin)).to_pos2();
    let hole = Rect::from_min_max(device(hole.min), device(hole.max)).intersect(bounds);
    let (Some(outer), Some(inner)) = (rect_path(bounds), rect_path(hole)) else {
        for mark in &art.marks {
            draw(pixmap, mark, transform, masks, origin);
        }
        return;
    };
    let mut builder = tiny_skia::PathBuilder::new();
    builder.push_path(&outer);
    builder.push_path(&inner);
    if let (Some(path), Some(mut mask), Some(mut layer)) =
        (builder.finish(), tiny_skia::Mask::new(width, height), tiny_skia::Pixmap::new(width, height))
    {
        mask.fill_path(&path, tiny_skia::FillRule::EvenOdd, true, tiny_skia::Transform::identity());
        for mark in &art.marks {
            draw(&mut layer, mark, transform, masks, origin);
        }
        pixmap.draw_pixmap(0, 0, layer.as_ref(), &tiny_skia::PixmapPaint::default(), tiny_skia::Transform::identity(), Some(&mask));
    }
}

/// `color` over the pixmap where a mask of `size` covers it: `cover` is the mask's alpha by pixel, row by row, its first
/// pixel at `left`, `top`.
fn composite(pixmap: &mut tiny_skia::Pixmap, [mw, mh]: [usize; 2], cover: impl Fn(usize) -> u8, [left, top]: [i64; 2], color: Color32) {
    let (width, height) = (i64::from(pixmap.width()), i64::from(pixmap.height()));
    let pixels = pixmap.pixels_mut();
    let src = color.to_array();
    for my in 0..mh {
        let y = top + my as i64;
        if !(0..height).contains(&y) {
            continue;
        }
        for mx in 0..mw {
            let x = left + mx as i64;
            let cover = u32::from(cover(my * mw + mx));
            if cover == 0 || !(0..width).contains(&x) {
                continue;
            }
            let [r, g, b, a] = src.map(|c| (u32::from(c) * cover + 127) / 255);
            let dst = &mut pixels[(y * width + x) as usize];
            let keep = 255 - a;
            let over = |s: u32, d: u8| (s + (u32::from(d) * keep + 127) / 255).min(255) as u8;
            let alpha = over(a, dst.alpha());
            let channel = |s: u32, d: u8| over(s, d).min(alpha);
            *dst = tiny_skia::PremultipliedColorU8::from_rgba(channel(r, dst.red()), channel(g, dst.green()), channel(b, dst.blue()), alpha)
                .unwrap_or(*dst);
        }
    }
}

impl CursorArt for Art {
    fn rasterise(&self, scale: f32, max_side: u16) -> Option<CursorBitmap> {
        self.rasterise_art(scale, max_side)
    }
}
