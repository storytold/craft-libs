//! A linear thumbnail has ink across the lower triangle, not just along the diagonal.

use super::{Contour, paint_thumbnail, to_curve};
use craft_ui::contract::Show as _;
use craft_ui::display::{Picture, PictureSize};
use craft_ui::list::ThumbAspect;
use craft_ui::testing::{Fixture, trial};
use egui::{Rect, Shape, Vec2};
use std::cell::Cell;
use std::rc::Rc;

#[trial]
fn linear_thumbnail_fills_below_the_curve() {
    let area = Rc::new(Cell::new(Rect::NOTHING));
    let painted = Rc::clone(&area);
    let curve = to_curve(&Contour::linear());
    let mut fixture = Fixture::new(move |ui| {
        let _ = Picture::painter("Contour", ThumbAspect::SQUARE, |painter, rect| {
            painted.set(rect);
            paint_thumbnail(painter, rect, &curve, None);
        })
        .extent(PictureSize::FitCentred)
        .show(ui);
    });
    fixture.theme(craft_theme::Mode::Light, craft_theme::Contrast::Standard).room(Vec2::splat(120.0)).idle(3);
    let rect = area.get();
    assert!(rect.is_positive());
    let shapes = fixture.frame_clipped_shapes();
    let above = shapes.iter().find_map(|(_, shape)| match shape {
        Shape::Rect(fill) if fill.rect == rect => Some(fill.fill),
        _ => None,
    });
    let filled = shapes.iter().any(|(_, shape)| {
        let Shape::Mesh(mesh) = shape else { return false };
        let reaches = |corner| mesh.vertices.iter().any(|vertex| vertex.pos.distance(corner) < 2.0);
        if reaches(rect.left_bottom()) && reaches(rect.right_top()) && reaches(rect.right_bottom()) && !reaches(rect.left_top()) {
            let ink = |color: egui::Color32| craft_theme::Rgba(color.to_array());
            let light = ink(above.expect("the upper fill"));
            let dark = ink(mesh.vertices[0].color);
            assert!(craft_theme::relative_luminance(light) > craft_theme::relative_luminance(dark));
            assert!(craft_theme::contrast_ratio(light, dark) >= craft_theme::non_text_contrast_min(craft_theme::Contrast::Standard));
            return true;
        }
        false
    });
    assert!(filled, "the fill joins both endpoints to the lower right");
}
