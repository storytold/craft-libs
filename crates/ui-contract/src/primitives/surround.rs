//! Painting the canvas surround: the fill around a document and the theme's pattern over it.

use super::textures::{TextureCache, UNTINTED};
use super::{CheckerArea, fill_polygon};
use crate::runtime::egui::scale::tessellation_options;
use crate::style::SurroundLook;
use egui::epaint::{RectShape, Tessellator, Vertex};
use egui::{Color32, ColorImage, Mesh, Pos2, Rect, Shape, TextureFilter, TextureOptions, TextureWrapMode};

/// The side of the pattern's tile, in points: one dot per tile.
const TILE: f32 = 22.0;

/// The dot's four texels at the tile centre and their share of the pattern colour's alpha, the dot an antialiased
/// point slightly off the texel grid.
const DOT: [((usize, usize), u8); 4] = [((10, 10), 255), ((11, 10), 110), ((10, 11), 110), ((11, 11), 60)];

/// Paints the surround `look` over `area`: the fill, and with a pattern one textured shape of the dot tile over it.
/// The tile is laid in screen space from the origin, so the dots hold still while the view scrolls or turns. A rect takes its corners; a quad (a piece of a turned pasteboard) is filled as `Draw` fills a polygon.
pub fn paint_surround(painter: &egui::Painter, area: CheckerArea, look: &SurroundLook) {
    match area {
        CheckerArea::Rect(rect, radius) => {
            painter.add(Shape::Rect(RectShape::filled(rect, radius, look.fill)));
        }
        CheckerArea::Quad(corners) => {
            // Adjacent pasteboard quads share their edges. Feathering each exposes the canvas underneath.
            let mesh = fill_polygon(&corners, look.fill, 0.0);
            if !mesh.is_empty() {
                painter.add(Shape::mesh(mesh));
            }
        }
    }
    let Some(pattern) = look.pattern else { return };
    let texture = dot_texture(painter.ctx(), pattern);
    let uv = |p: Pos2| (p.to_vec2() / TILE).to_pos2();
    let shape = match area {
        CheckerArea::Rect(rect, radius) => {
            Shape::Rect(RectShape::filled(rect, radius, UNTINTED).with_texture(texture, Rect::from_min_max(uv(rect.min), uv(rect.max))))
        }
        CheckerArea::Quad(corners) => {
            let mut mesh = Mesh::with_texture(texture);
            mesh.vertices.extend(corners.iter().map(|&pos| Vertex { pos, uv: uv(pos), color: UNTINTED }));
            mesh.indices.extend([0, 1, 2, 0, 2, 3]);
            Shape::mesh(mesh)
        }
    };
    painter.add(shape);
}

/// A tessellator that turns the shapes painted around a page into the triangles egui draws at `pixels_per_point`. It has
/// no font atlas, which only text and small discs use.
pub fn surround_tessellator(ctx: &egui::Context, pixels_per_point: f32) -> Tessellator {
    Tessellator::new(pixels_per_point, tessellation_options(ctx), [1, 1], Vec::new())
}

/// The repeating tile a surround's pattern is painted with: its texture and what the texture shows, for code that has to
/// know the colour painted at a point.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SurroundTile {
    texture: egui::TextureId,
    pattern: Color32,
}

impl SurroundTile {
    /// The tile [`paint_surround`] paints `look`'s pattern with; `None` for a look without one.
    pub fn of(ctx: &egui::Context, look: &SurroundLook) -> Option<Self> {
        look.pattern.map(|pattern| SurroundTile { texture: dot_texture(ctx, pattern), pattern })
    }

    /// The tile's texture.
    pub fn texture(&self) -> egui::TextureId {
        self.texture
    }

    /// The tile's colour at the texture coordinates `uv`, premultiplied, from 0 to 1 each: filtered and repeated as
    /// the renderer samples it.
    pub fn texel(&self, uv: Pos2) -> [f32; 4] {
        let at = [uv.x, uv.y].map(|v| v.rem_euclid(1.0) * TILE - 0.5);
        let mut sum = [0.0; 4];
        for ((x, y), share) in DOT {
            // The texel's share at `at`; the dot lies away from the tile's edge, so no neighbour wraps round.
            let weight = [(x, at[0]), (y, at[1])].map(|(texel, at)| (1.0 - (texel as f32 - at).abs()).max(0.0));
            let texel = dot_texel(self.pattern, share).to_array();
            for (sum, value) in sum.iter_mut().zip(texel) {
                *sum += weight[0] * weight[1] * f32::from(value) / 255.0;
            }
        }
        sum
    }
}

/// A dot's texel with `share` of the pattern colour's alpha.
fn dot_texel(pattern: Color32, share: u8) -> Color32 {
    let [r, g, b, a] = pattern.to_srgba_unmultiplied();
    let alpha = (u16::from(a) * u16::from(share) / 255) as u8;
    Color32::from_rgba_unmultiplied(r, g, b, alpha)
}

/// The repeating tile of one `pattern` dot, from the runtime's texture cache: one texture per pattern colour.
fn dot_texture(ctx: &egui::Context, pattern: Color32) -> egui::TextureId {
    let options = TextureOptions {
        magnification: TextureFilter::Linear,
        minification: TextureFilter::Linear,
        wrap_mode: TextureWrapMode::Repeat,
        mipmap_mode: None,
    };
    TextureCache::texture_with(ctx, ("craft-ui-surround", pattern), options, || {
        let side = TILE as usize;
        let mut pixels = vec![Color32::TRANSPARENT; side * side];
        for ((x, y), share) in DOT {
            if let Some(pixel) = pixels.get_mut(y * side + x) {
                *pixel = dot_texel(pattern, share);
            }
        }
        ColorImage::new([side, side], pixels)
    })
}
