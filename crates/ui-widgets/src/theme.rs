//! Paint-only theme effects.

use egui::{Color32, Rect, Shape, pos2};

/// Paint-only bottom-edge accent glow for a hover-highlighted group.
/// Drive `strength` with `cx.anim_bool` and `spec::HOVER` so the motion
/// policy applies. Height is capped at the rect height and 4096 points.
/// Invalid geometry, or non-positive strength or height, yields `Shape::Noop`.
pub fn edge_glow(rect: Rect, color: Color32, strength: f32, height: f32) -> Shape {
    if !rect.is_finite()
        || rect.width() <= 0.0
        || rect.height() <= 0.0
        || rect.size().max_elem() > 1_000_000.0
        || !strength.is_finite()
        || strength <= 0.0
        || !height.is_finite()
        || height <= 0.0
    {
        return Shape::Noop;
    }
    let height = height.min(rect.height()).min(4096.0);
    let soft = (rect.width() * 0.3).min(22.0);
    let xs = [rect.left(), rect.left() + soft, rect.right() - soft, rect.right()];
    let mut mesh = egui::Mesh::default();
    for (y, vertical) in [(rect.bottom(), 1.0), (rect.bottom() - height, 0.0)] {
        for (i, &x) in xs.iter().enumerate() {
            let side = if i == 0 || i == 3 { 0.0 } else { 1.0 };
            mesh.colored_vertex(pos2(x, y), color.gamma_multiply(strength.min(1.0) * vertical * side));
        }
    }
    for i in 0..3_u32 {
        mesh.add_triangle(i, i + 1, i + 5);
        mesh.add_triangle(i, i + 5, i + 4);
    }
    Shape::mesh(mesh)
}
