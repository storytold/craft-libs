//! The pixel grid on screen: what a frame paints, rasterised to device pixels, at a fractional zoom on a Retina-class
//! display, over a document whose every cell has a line colour of its own.

use craft_behavior::kurbo::Point;
use craft_behavior::{CanvasView, PixelSize};
use craft_ui::canvas::{Canvas, PixelRect, RasterSource};
use craft_ui::canvas_controls::PixelGrid;
use craft_ui::contract::{Show as _, ShowContainer as _};
use craft_ui::primitives::Revision;
use craft_ui::testing::{Fixture, trial};
use egui::epaint::{ClippedPrimitive, Primitive};
use egui::{Color32, ColorImage, FullOutput, Pos2, Rect, TextureFilter, TextureId, TextureOptions, Vec2};
use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;

const ROOM: Vec2 = Vec2::new(700.0, 450.0);
const PIXELS_PER_POINT: f32 = 2.0;
/// Device pixels per document pixel: 551.8 percent, where no line spacing is a whole number of device pixels.
const DEVICE_ZOOM: f64 = 5.518;
const SIZE: [u32; 2] = [1200, 800];

/// A dark document seen through five alphas, laid out so that no cell has the alpha of a neighbour: each cell's grid
/// line differs from the next one's, as over a noisy photograph. Inside `changed` (from revision 2) the alphas move on
/// by one.
struct Speckled {
    changed: Cell<Option<PixelRect>>,
}

impl Speckled {
    fn new() -> Rc<Self> {
        Rc::new(Speckled { changed: Cell::new(None) })
    }

    fn alpha(&self, x: i32, y: i32) -> f32 {
        let inside = self.changed.get().is_some_and(|rect| (rect.x0..rect.x1).contains(&x) && (rect.y0..rect.y1).contains(&y));
        let level = (x * 2 + y * 3 + i32::from(inside)).rem_euclid(5);
        0.6 + 0.1 * level as f32
    }
}

impl RasterSource for Speckled {
    fn size(&self) -> PixelSize {
        PixelSize::new(SIZE[0], SIZE[1])
    }

    fn revision(&self) -> Revision {
        Revision::new(if self.changed.get().is_some() { 2 } else { 1 })
    }

    fn damage(&self, since: Revision) -> Option<PixelRect> {
        match (since.get(), self.changed.get()) {
            (1, Some(rect)) => Some(rect),
            (2, Some(_)) | (1, None) => Some(PixelRect::default()),
            _ => None,
        }
    }

    fn read(&self, region: PixelRect, _: u32, out: &mut ColorImage) {
        let width = region.width() as usize;
        for (at, pixel) in out.pixels.iter_mut().enumerate() {
            let (x, y) = (region.x0 + (at % width) as i32, region.y0 + (at / width) as i32);
            *pixel = Color32::from_rgba_unmultiplied(0, 0, 0, (self.alpha(x, y) * 255.0).round() as u8);
        }
    }
}

fn view() -> CanvasView {
    let centre = Point::new(f64::from(SIZE[0]) / 2.0, f64::from(SIZE[1]) / 2.0);
    CanvasView::new(Rect::from_min_size(Pos2::ZERO, ROOM), centre, DEVICE_ZOOM / f64::from(PIXELS_PER_POINT))
}

fn grid_fixture(source: Rc<Speckled>) -> Fixture {
    let view = view();
    let mut fixture = Fixture::new(move |ui| {
        Canvas::new("Document").view(view).show(ui, |ui, body| {
            let _ = PixelGrid::new("Pixel grid", &*source).show_at(ui, body.rect);
        });
    });
    fixture.room(ROOM).pixels_per_point(PIXELS_PER_POINT).record_paint();
    fixture
}

/// The device pixels of the room, as premultiplied colour over black.
struct Screen {
    width: usize,
    height: usize,
    pixels: Vec<[f32; 4]>,
}

/// The textures a renderer would hold after applying every texture change it was sent.
#[derive(Default)]
struct Textures(HashMap<TextureId, (ColorImage, TextureOptions)>);

impl Textures {
    fn apply(&mut self, paint: &FullOutput) {
        for (id, deltas) in &paint.textures_delta.set {
            for delta in deltas {
                let egui::ImageData::Color(image) = &delta.image;
                match delta.pos {
                    None => drop(self.0.insert(*id, ((**image).clone(), delta.options))),
                    Some([x0, y0]) => {
                        let (target, _) = self.0.get_mut(id).expect("a patch lands on a texture");
                        let stride = target.width();
                        for y in 0..image.height() {
                            for x in 0..image.width() {
                                target.pixels[(y0 + y) * stride + x0 + x] = image.pixels[y * image.width() + x];
                            }
                        }
                    }
                }
            }
        }
        for id in &paint.textures_delta.free {
            self.0.remove(id);
        }
    }

    /// The premultiplied colour at `uv`; the font texture's shapes are plain colour.
    fn sample(&self, id: TextureId, uv: Pos2) -> [f32; 4] {
        let Some((image, options)) = self.0.get(&id).filter(|_| id != TextureId::default()) else { return [1.0; 4] };
        let (width, height) = (image.width() as f32, image.height() as f32);
        let texel = |x: f32, y: f32| {
            let (x, y) = (x.clamp(0.0, width - 1.0) as usize, y.clamp(0.0, height - 1.0) as usize);
            image.pixels[y * image.width() + x].to_array().map(|v| f32::from(v) / 255.0)
        };
        let (x, y) = (uv.x * width - 0.5, uv.y * height - 0.5);
        if options.magnification == TextureFilter::Nearest {
            return texel(x.round(), y.round());
        }
        let (fx, fy) = (x - x.floor(), y - y.floor());
        let (a, b, c, d) = (texel(x.floor(), y.floor()), texel(x.ceil(), y.floor()), texel(x.floor(), y.ceil()), texel(x.ceil(), y.ceil()));
        std::array::from_fn(|i| (a[i] * (1.0 - fx) + b[i] * fx) * (1.0 - fy) + (c[i] * (1.0 - fx) + d[i] * fx) * fy)
    }
}

/// What the frames `fixture` ran since the last call painted, on a renderer that holds `textures`.
fn painted(fixture: &mut Fixture, textures: &mut Textures) -> Screen {
    let paint = fixture.take_paint().expect("the frames recorded their paint");
    rasterise(fixture.ctx(), paint, textures)
}

/// The frame `paint` describes, tessellated by `ctx` and filled pixel centre by pixel centre with the top-left rule.
fn rasterise(ctx: &egui::Context, mut paint: FullOutput, textures: &mut Textures) -> Screen {
    textures.apply(&paint);
    paint.textures_delta.clear();
    let ppp = paint.pixels_per_point;
    let (width, height) = ((ROOM.x * ppp) as usize, (ROOM.y * ppp) as usize);
    let mut pixels = vec![[0.0f32; 4]; width * height];
    for ClippedPrimitive { clip_rect, primitive } in ctx.tessellate(std::mem::take(&mut paint.shapes), ppp) {
        let Primitive::Mesh(mesh) = primitive else { continue };
        let clip = Rect::from_min_max((clip_rect.min.to_vec2() * ppp).to_pos2(), (clip_rect.max.to_vec2() * ppp).to_pos2());
        for triangle in mesh.indices.chunks_exact(3) {
            let [a, b, c] = [0, 1, 2].map(|i| mesh.vertices[triangle[i] as usize]);
            let [pa, pb, pc] = [a.pos, b.pos, c.pos].map(|p| (p.to_vec2() * ppp).to_pos2());
            let area = (pb - pa).x * (pc - pa).y - (pb - pa).y * (pc - pa).x;
            if area == 0.0 {
                continue;
            }
            let bounds = Rect::from_points(&[pa, pb, pc]).intersect(clip);
            let edge = |p: Pos2, q: Pos2, at: Pos2| {
                let value = ((q - p).x * (at - p).y - (q - p).y * (at - p).x) * area.signum();
                let d = (q - p) * area.signum();
                value > 0.0 || (value == 0.0 && (d.y < 0.0 || (d.y == 0.0 && d.x > 0.0)))
            };
            for y in (bounds.min.y.floor().max(0.0) as usize)..(bounds.max.y.ceil().min(height as f32) as usize) {
                for x in (bounds.min.x.floor().max(0.0) as usize)..(bounds.max.x.ceil().min(width as f32) as usize) {
                    let at = Pos2::new(x as f32 + 0.5, y as f32 + 0.5);
                    if !clip.contains(at) || !(edge(pb, pc, at) && edge(pc, pa, at) && edge(pa, pb, at)) {
                        continue;
                    }
                    let wa = ((pc - pb).x * (at - pb).y - (pc - pb).y * (at - pb).x) / area;
                    let wb = ((pa - pc).x * (at - pc).y - (pa - pc).y * (at - pc).x) / area;
                    let wc = 1.0 - wa - wb;
                    let uv = Pos2::new(a.uv.x * wa + b.uv.x * wb + c.uv.x * wc, a.uv.y * wa + b.uv.y * wb + c.uv.y * wc);
                    let texel = textures.sample(mesh.texture_id, uv);
                    let tint: [f32; 4] = std::array::from_fn(|i| {
                        let channel = |v: egui::epaint::Vertex| f32::from(v.color.to_array()[i]) / 255.0;
                        channel(a) * wa + channel(b) * wb + channel(c) * wc
                    });
                    let source: [f32; 4] = std::array::from_fn(|i| texel[i] * tint[i]);
                    let target = &mut pixels[y * width + x];
                    *target = std::array::from_fn(|i| source[i] + target[i] * (1.0 - source[3]));
                }
            }
        }
    }
    Screen { width, height, pixels }
}

impl Screen {
    fn at(&self, x: i64, y: i64) -> [f32; 4] {
        let inside = (0..self.width as i64).contains(&x) && (0..self.height as i64).contains(&y);
        if inside { self.pixels[y as usize * self.width + x as usize] } else { [0.0; 4] }
    }

    /// The strongest change from `interior` among the three device pixels across a line around `at`.
    fn line(&self, at: Pos2, vertical: bool, interior: [f32; 4]) -> f32 {
        let (x, y) = ((at.x * PIXELS_PER_POINT).floor() as i64, (at.y * PIXELS_PER_POINT).floor() as i64);
        (-1..=1)
            .map(|step| if vertical { self.at(x + step, y) } else { self.at(x, y + step) })
            .map(|pixel| (0..3).map(|i| (pixel[i] - interior[i]).abs()).fold(0.0, f32::max))
            .fold(0.0, f32::max)
    }

    fn device(&self, at: Pos2) -> [f32; 4] {
        self.at((at.x * PIXELS_PER_POINT).floor() as i64, (at.y * PIXELS_PER_POINT).floor() as i64)
    }
}

/// The cells wholly inside the view, two cells in from its edges.
fn cells_in_view() -> impl Iterator<Item = (i32, i32)> {
    let shown = view().visible();
    let (x0, y0, x1, y1) = (shown.x0.ceil() as i32 + 2, shown.y0.ceil() as i32 + 2, shown.x1.floor() as i32 - 2, shown.y1.floor() as i32 - 2);
    (y0..y1).flat_map(move |y| (x0..x1).map(move |x| (x, y)))
}

/// The line a frame shows along each cell's left and top edge, against the coverage the grid gives that cell, as
/// `(vertical, x, y, shown / coverage)`.
fn edge_strengths(screen: &Screen, source: &Speckled) -> Vec<(bool, i32, i32, f32)> {
    let view = view();
    let screen_at = |x: f64, y: f64| view.to_screen(Point::new(x, y));
    let mut out = Vec::new();
    for (x, y) in cells_in_view() {
        let coverage = PixelGrid::cell_color([0.0, 0.0, 0.0, source.alpha(x, y)]).expect("a dark cell has a line").a();
        let interior = screen.device(screen_at(f64::from(x) + 0.5, f64::from(y) + 0.5));
        let left = screen.line(screen_at(f64::from(x), f64::from(y) + 0.5), true, interior);
        let top = screen.line(screen_at(f64::from(x) + 0.5, f64::from(y)), false, interior);
        out.push((true, x, y, left * 255.0 / f32::from(coverage)));
        out.push((false, x, y, top * 255.0 / f32::from(coverage)));
    }
    out
}

/// At 551.8 percent on a two-pixels-per-point display, over a document whose cells all differ, every cell edge in
/// view gets its line in both directions, one strength across the whole view: no part of the view is left with fewer
/// lines than another (photocraft: the lower part of the view had only vertical lines, or none).
#[trial]
fn every_cell_edge_in_view_shows_its_line_at_a_fractional_zoom() {
    let source = Speckled::new();
    let mut fixture = grid_fixture(Rc::clone(&source));
    fixture.settle();
    let screen = painted(&mut fixture, &mut Textures::default());
    let strengths = edge_strengths(&screen, &source);
    let missing: Vec<_> = strengths.iter().filter(|(.., strength)| *strength < 0.05).collect();
    let (vertical, horizontal) = (missing.iter().filter(|edge| edge.0).count(), missing.iter().filter(|edge| !edge.0).count());
    assert!(
        missing.is_empty(),
        "{vertical} vertical and {horizontal} horizontal of {} cell edges in view show no line; first: {:?}",
        strengths.len(),
        missing.first()
    );
    let (weakest, strongest) = strengths.iter().fold((f32::MAX, 0.0f32), |(lo, hi), edge| (lo.min(edge.3), hi.max(edge.3)));
    assert!(weakest > 0.75 * strongest, "every line shows its cell's coverage alike: {weakest} against {strongest}");
}

/// A change to part of the picture redraws the grid there, and the grid then looks as a grid drawn afresh over the
/// changed picture does.
#[trial]
fn a_grid_redrawn_after_a_change_to_part_of_the_picture_matches_a_fresh_one() {
    let changed = PixelRect::new(590, 390, 610, 405);
    let source = Speckled::new();
    let mut fixture = grid_fixture(Rc::clone(&source));
    let mut textures = Textures::default();
    fixture.settle();
    let before = painted(&mut fixture, &mut textures);
    source.changed.set(Some(changed));
    fixture.frame(Vec::new()).settle();
    let after = painted(&mut fixture, &mut textures);

    let fresh_source = Speckled::new();
    fresh_source.changed.set(Some(changed));
    let mut fresh = grid_fixture(Rc::clone(&fresh_source));
    fresh.settle();
    let fresh = painted(&mut fresh, &mut Textures::default());

    let differing = |a: &Screen, b: &Screen| a.pixels.iter().zip(&b.pixels).filter(|(a, b)| (0..4).any(|i| (a[i] - b[i]).abs() > 1e-3)).count();
    assert!(differing(&before, &after) > 0, "the change shows in the grid");
    assert_eq!(differing(&after, &fresh), 0, "the redrawn grid is the grid of the changed picture");
}
