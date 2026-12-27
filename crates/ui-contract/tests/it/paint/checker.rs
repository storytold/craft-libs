//! The checkerboard over a quad: its cells run along the quad's edges, so a turned or mirrored document's cells turn
//! with it (storytold/photocraft#34342).

use craft_theme::{Contrast, Mode};
use craft_ui::primitives::{Checker, CheckerArea};
use craft_ui::testing::trial;
use egui::{Context, Pos2, Shape, Vec2, pos2, vec2};

/// The texture coordinates of the quad's corners, the checkerboard drawn from its first corner.
fn corner_uvs(corners: [Pos2; 4]) -> [Pos2; 4] {
    let tokens = craft_ui::testing::style::tokens(Mode::Light, Contrast::Standard);
    let shape = Checker::new().size(8.0).shape(&Context::default(), &tokens, CheckerArea::Quad(corners), corners[0]);
    let Shape::Mesh(mesh) = shape else { panic!("a quad's checkerboard is a mesh") };
    std::array::from_fn(|i| mesh.vertices[i].uv)
}

/// The square of side `side` from `at`, its edges along `x` and the axis a quarter turn clockwise from it (mirrored
/// to the other side with `mirror`), corners in order from its top-left.
fn square(at: Pos2, x: Vec2, side: f32, mirror: bool) -> [Pos2; 4] {
    let y = if mirror { vec2(x.y, -x.x) } else { vec2(-x.y, x.x) };
    [at, at + x * side, at + (x + y) * side, at + y * side]
}

#[trial]
fn quad_cells_run_along_its_edges() {
    let at = pos2(100.0, 80.0);
    for (case, x, mirror) in [
        ("upright", vec2(1.0, 0.0), false),
        ("turned 30°", vec2(30f32.to_radians().cos(), 30f32.to_radians().sin()), false),
        ("a quarter turn", vec2(0.0, 1.0), false),
        ("mirrored", vec2(-1.0, 0.0), true),
    ] {
        let [first, along_x, _, along_y] = corner_uvs(square(at, x, 64.0, mirror));
        let (dx, dy) = (along_x - first, along_y - first);
        assert!(dx.y.abs() < 1e-4 && dx.x > 0.0, "{case}: the first edge runs along the cells' rows, got {dx:?}");
        assert!(dy.x.abs() < 1e-4 && dy.y > 0.0, "{case}: the last edge runs along the cells' columns, got {dy:?}");
        assert!((dx.x - dy.y).abs() < 1e-4, "{case}: the cells are square, got {dx:?} and {dy:?}");
    }
}
