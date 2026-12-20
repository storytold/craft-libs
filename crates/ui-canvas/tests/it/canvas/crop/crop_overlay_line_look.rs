//! The crop overlay's guide lines: a light line one physical pixel wide that reads on a mid-grey, a black and a white
//! image alike, at every zoom, for every guide and the turn grid (photocraft#17670).

use super::{CropBox, CropGuide, GUIDE_MIN, GuideShow, Point, Pos2, RECT, Rig, Setup, Vec2, trial};
use craft_behavior::CanvasView;
use craft_theme::Mode;
use craft_ui::runtime::env::RootEnv;
use egui::Color32;
use egui::epaint::ColorMode;

/// A guide path one frame paints: its points, its width in points and its colour.
struct Stroke {
    points: Vec<Pos2>,
    width: f32,
    color: Color32,
}

/// Every open path one frame paints that is longer than any corner bracket or edge bar: the guide lines. The frame
/// is recorded as a renderer takes it, so it paints at the scale `Frames::pixels_per_point` set.
fn guide_strokes(rig: &mut Rig) -> Vec<Stroke> {
    fn collect(shape: egui::Shape, out: &mut Vec<Stroke>) {
        match shape {
            egui::Shape::Vec(shapes) => shapes.into_iter().for_each(|shape| collect(shape, out)),
            egui::Shape::Path(path) if !path.closed && path.points.windows(2).map(|w| w[0].distance(w[1])).sum::<f32>() > GUIDE_MIN => {
                if let ColorMode::Solid(color) = path.stroke.color {
                    out.push(Stroke { points: path.points, width: path.stroke.width, color });
                }
            }
            _ => {}
        }
    }
    rig.frames.record_paint();
    rig.frame(Vec::new());
    let mut out = Vec::new();
    for clipped in rig.frames.take_paint().map(|paint| paint.shapes).unwrap_or_default() {
        collect(clipped.shape, &mut out);
    }
    out
}

/// The grey a pixel fully under `color` reads over a grey `under` (the colour is premultiplied, as egui paints it).
fn over(color: Color32, under: u8) -> f32 {
    f32::from(color.r()) + f32::from(under) * (1.0 - f32::from(color.a()) / 255.0)
}

/// `stroke` is a light line one physical pixel wide at `pixels_per_point`: on a pixel it reads at least 230 over grey
/// 128 (the reference application reads 244), at least 190 over black (204) and a visible step darker than white
/// (235); a level or upright line lies on a pixel's centre, so it covers one pixel in full.
fn assert_light_hairline(stroke: &Stroke, pixels_per_point: f32, what: &str) {
    assert!((stroke.width * pixels_per_point - 1.0).abs() < 1e-3, "{what}: one physical pixel wide, not {} points", stroke.width);
    let (grey, black, white) = (over(stroke.color, 128), over(stroke.color, 0), over(stroke.color, 255));
    assert!(grey >= 230.0, "{what}: reads {grey} over grey 128");
    assert!(black >= 190.0, "{what}: reads {black} over black");
    assert!(white <= 247.0, "{what}: reads {white} over white, too close to it to see");
    if let [a, b] = stroke.points.as_slice() {
        let off_centre = |v: f32| ((v * pixels_per_point).fract() - 0.5).abs();
        if (a.y - b.y).abs() < 1e-3 {
            assert!(off_centre(a.y) < 1e-2, "{what}: the level line at y {} lies on a pixel centre", a.y);
        } else if (a.x - b.x).abs() < 1e-3 {
            assert!(off_centre(a.x) < 1e-2, "{what}: the upright line at x {} lies on a pixel centre", a.x);
        }
    }
}

/// The root values of a light or a dark theme: the line must not lean on the canvas colour around it.
fn root(mode: Mode) -> RootEnv {
    let mut root = RootEnv::default();
    root.mode = mode.into();
    root
}

#[trial]
fn every_guide_is_a_light_hairline_at_every_zoom_and_display_scale() {
    for (mode, guide) in [Mode::Light, Mode::Dark].into_iter().flat_map(|mode| CropGuide::ALL.map(|guide| (mode, guide))) {
        for zoom in [0.5, 1.0, 2.0] {
            for pixels_per_point in [1.0, 1.5, 2.0] {
                let mut setup = Setup::new();
                setup.guide = Some((guide, 0));
                setup.guide_show = GuideShow::Always;
                setup.view = CanvasView::new(egui::Rect::ZERO, Point::new(200.0, 150.0), zoom);
                let mut rig = Rig::new(CropBox::upright(RECT), setup);
                rig.frames.pixels_per_point(pixels_per_point);
                rig.frames.root(root(mode));
                rig.frame(Vec::new());
                let strokes = guide_strokes(&mut rig);
                let what = format!("{guide:?} at {zoom}x, {pixels_per_point} px/pt, {mode:?}");
                assert!(!strokes.is_empty(), "{what}: the guide shows");
                for stroke in &strokes {
                    assert_light_hairline(stroke, pixels_per_point, &what);
                }
            }
        }
    }
}

#[trial]
fn the_turn_grid_is_the_same_light_hairline() {
    let mut setup = Setup::image(0.0, false);
    setup.guide = Some((CropGuide::Thirds, 0));
    setup.guide_show = GuideShow::Always;
    let mut rig = Rig::new(CropBox::upright(RECT), setup);
    rig.frames.pixels_per_point(2.0);
    rig.frames.root(root(Mode::Dark));
    let from = rig.at(40.0, 150.0);
    rig.press(from);
    rig.move_to(from + Vec2::new(0.0, -12.0));
    rig.move_to(from + Vec2::new(0.0, -24.0));
    assert!(rig.look().through_centre(), "the turn grid shows while the image turns");
    let strokes = guide_strokes(&mut rig);
    assert!(!strokes.is_empty(), "the turn grid paints lines");
    for stroke in &strokes {
        assert_light_hairline(stroke, 2.0, "the turn grid");
    }
    rig.release(from);
}
