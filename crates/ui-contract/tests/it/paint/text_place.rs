//! `Draw::text` places a run in its rect by the run's alignment, mirrored under right-to-left, and `Draw::mark_within`
//! keeps a mark inside its room.

use craft_theme::{Contrast, Mode};
use craft_ui::contract::{Common, Component, Cx, PaintUi, Role, Show as _};
use craft_ui::primitives::{Draw, DrawEnv, FlagMark, HAlign, PaintRecord, TextRun};
use craft_ui::runtime::env::Direction;
use craft_ui::style::{Ink, StyleCx};
use craft_ui::testing::{Fixture, Frames, style, trial};
use craft_ui_test_kit::contract::PlainStyle;
use egui::emath::TSTransform;
use egui::epaint::Primitive;
use egui::{Pos2, Rect, Response, Shape, Vec2, pos2, vec2};
use std::cell::RefCell;
use std::f32::consts::{FRAC_PI_2, FRAC_PI_4};

const AT: Rect = Rect { min: Pos2::new(10.0, 10.0), max: Pos2::new(310.0, 40.0) };

/// Paints one short run across its whole rect.
#[derive(craft_ui::contract::Component)]
struct Placed {
    #[common]
    common: Common,
    align: HAlign,
}

impl Component for Placed {
    const ROLE: Role = Role::LABEL;
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: PlacedStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        ui.draw().text(cx.rect, &TextRun::new("ab").align(self.align));
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

/// The room before and after the painted text, along the rect's width.
fn gaps(align: HAlign, direction: Direction) -> (f32, f32) {
    let mut fixture = Fixture::new(move |ui| {
        Placed { common: Common::new(), align }.show_at(ui, AT);
    });
    fixture.direction(direction).settle();
    let text = fixture.shape_bounds().iter().filter(|shape| AT.contains_rect(**shape)).fold(Rect::NOTHING, |all, shape| all.union(*shape));
    assert!(text.is_positive(), "the run painted inside its rect");
    (text.left() - AT.left(), AT.right() - text.right())
}

#[trial]
fn a_run_sits_in_its_rect_by_its_alignment() {
    let (before, after) = gaps(HAlign::Start, Direction::Ltr);
    assert!(before < after, "Start sits at the left: {before} < {after}");
    let (before, after) = gaps(HAlign::Center, Direction::Ltr);
    assert!((before - after).abs() <= 1.5, "Center sits in the middle: {before} ~ {after}");
    let (before, after) = gaps(HAlign::End, Direction::Ltr);
    assert!(after < before, "End sits at the right: {after} < {before}");
    let (before, after) = gaps(HAlign::Start, Direction::Rtl);
    assert!(after < before, "Start sits at the right under right-to-left: {after} < {before}");
    let (before, after) = gaps(HAlign::End, Direction::Rtl);
    assert!(before < after, "End sits at the left under right-to-left: {before} < {after}");
}

/// Where a question mark turned by `angle` shows on the screen when `Draw::mark_within` paints it in `room` on a layer
/// under `view`, at `scale` pixels per point: the bounds of its tessellated glyph inside the clip rect, whose edges the
/// renderers round to the nearest pixel.
fn mark_shown(scale: f32, view: TSTransform, angle: f32, room: Rect) -> Rect {
    mark_painted(scale, view, angle, room).expect("a mark")
}

/// [`mark_shown`], or `None` where no mark is painted.
fn mark_painted(scale: f32, view: TSTransform, angle: f32, room: Rect) -> Option<Rect> {
    let tokens = style::tokens(Mode::Dark, Contrast::Standard);
    let mut frames = Frames::new();
    frames.pixels_per_point(scale);
    frames.record_paint();
    frames.frame(Vec::new(), |ui| {
        ui.ctx().set_transform_layer(ui.layer_id(), view);
        let record = RefCell::new(PaintRecord::default());
        let env = DrawEnv { tokens: &tokens, direction: Direction::Ltr, ink: Ink::default(), mark: FlagMark::default() };
        Draw::new(ui.painter(), &record, env).mark_within(&TextRun::new("?").rotated(angle), room);
    });
    let mut paint = frames.take_paint().expect("the frame's paint is kept");
    paint.textures_delta.clear();
    let marks: Vec<_> = paint.shapes.into_iter().filter(|clipped| matches!(&clipped.shape, Shape::Text(text) if text.galley.text() == "?")).collect();
    assert!(marks.len() <= 1, "one mark at most: {marks:?}");
    if marks.is_empty() {
        return None;
    }
    let shown = frames.ctx.tessellate(marks, paint.pixels_per_point).into_iter().filter_map(|primitive| match primitive.primitive {
        Primitive::Mesh(mesh) => {
            let clip = primitive.clip_rect * scale;
            let scissor = Rect::from_min_max(clip.min.round(), clip.max.round()) * (1.0 / scale);
            Some(mesh.calc_bounds().intersect(scissor))
        }
        Primitive::Callback(_) => None,
    });
    Some(shown.fold(Rect::NOTHING, Rect::union))
}

/// A mark shows inside its room, in the middle to the nearest pixel, once egui has moved its text to a whole pixel: for
/// an upright and a turned run, in rooms off the pixel grid that are larger than the mark, as large and smaller, at whole
/// and fractional display scales and on a zoomed layer.
#[trial]
fn a_mark_shows_inside_its_room_on_the_pixels_of_the_screen() {
    let views = [TSTransform::IDENTITY, TSTransform::new(vec2(3.3, -2.6), 1.5)];
    for (scale, view) in [1.0, 1.25, 2.0].into_iter().flat_map(|scale| views.map(|view| (scale, view))) {
        for angle in [0.0, FRAC_PI_2, FRAC_PI_4] {
            let whole = mark_shown(scale, view, angle, Rect::from_center_size(pos2(120.0, 120.0), Vec2::splat(60.0)));
            for share in [1.4, 1.0, 0.6] {
                let room = Rect::from_min_size(pos2(100.25, 100.6), whole.size() / view.scaling * share);
                let (shown, room) = (mark_shown(scale, view, angle, room), view * room);
                let case = format!("{scale} pixels per point, {view:?}, turned {angle}, {share} of its size");
                assert!(shown.is_positive() && room.expand(0.02 / scale).contains_rect(shown), "{case}: {shown:?} shows inside {room:?}");
                let off = (shown.center() - room.center()).abs().max_elem() * scale;
                assert!(off <= 0.52, "{case}: {shown:?} is {off} pixels from the middle of {room:?}");
            }
        }
    }
}

/// A mark keeps its size and its place in a room of exactly its size on whole pixels.
#[trial]
fn a_mark_fills_a_room_of_its_own_size() {
    for scale in [1.0, 1.25, 2.0] {
        let whole = mark_shown(scale, TSTransform::IDENTITY, 0.0, Rect::from_center_size(pos2(120.0, 120.0), Vec2::splat(60.0)));
        let shown = mark_shown(scale, TSTransform::IDENTITY, 0.0, whole);
        assert!(shown.is_positive() && whole.expand(0.02).contains_rect(shown), "{shown:?} is inside {whole:?}");
        assert!(shown.expand(0.02).contains_rect(whole), "{shown:?} is as large as {whole:?}");
    }
}

/// A mark in a room with one whole pixel inside it shows on that pixel alone. In a room with none it shows on the pixel
/// at the middle of the room, also where both edges of the room round to the same pixel edge.
#[trial]
fn a_mark_in_a_room_smaller_than_a_glyph_shows_on_one_pixel() {
    let views = [TSTransform::IDENTITY, TSTransform::new(vec2(3.3, -2.6), 1.5)];
    for (scale, view) in [1.0, 1.25, 2.0].into_iter().flat_map(|scale| views.map(|view| (scale, view))) {
        // The edges of the room and the first edge of the pixel that shows, in pixels of the screen.
        for (from, to, pixel) in [(100.4, 102.3, 101.0), (100.3, 101.8, 101.0), (100.6, 101.45, 101.0), (100.1, 100.4, 100.0)] {
            let on_screen = |from: f32, to: f32| Rect::from_min_max(pos2(from, from), pos2(to, to)) * (1.0 / scale);
            let shown = mark_shown(scale, view, 0.0, view.inverse() * on_screen(from, to));
            let expected = on_screen(pixel, pixel + 1.0);
            let off = (shown.min - expected.min).abs().max_elem().max((shown.max - expected.max).abs().max_elem());
            assert!(off * scale <= 0.02, "{scale} pixels per point, {view:?}, from {from} to {to}: {shown:?} is the pixel {expected:?}");
        }
    }
}

/// A mark cut to one row of pixels in a low room stays in the middle of the room's width, to the nearest pixel.
#[trial]
fn a_mark_cut_along_one_axis_stays_in_the_middle_of_the_other() {
    for scale in [1.0, 1.25, 2.0] {
        // With a fraction of a pixel at one end only, for marks an odd and an even number of pixels wide.
        for right in [105.0, 106.0, 111.0, 112.0] {
            let room = Rect::from_min_max(pos2(100.1, 100.4), pos2(right, 101.8)) * (1.0 / scale);
            let shown = mark_shown(scale, TSTransform::IDENTITY, 0.0, room);
            let off = (shown.center().x - room.center().x).abs() * scale;
            assert!(off <= 0.52, "{scale} pixels per point: {shown:?} is {off} pixels from the middle of {room:?}");
            let row = shown.y_range() * scale;
            let off = (row.min - 101.0).abs().max((row.max - 102.0).abs());
            assert!(off <= 0.02, "{scale} pixels per point: {row:?} is the row 101 to 102");
        }
    }
}

/// A room a rounding error wide or high, as where two rects only touch, shows no mark.
#[trial]
fn a_mark_in_a_room_a_rounding_error_wide_is_not_painted() {
    for scale in [1.0, 1.25, 2.0] {
        for size in [vec2(1e-3, 20.0), vec2(20.0, 1e-3)] {
            let room = Rect::from_min_size(pos2(100.5, 100.5), size) * (1.0 / scale);
            assert!(room.is_positive(), "{room:?} has an area");
            let painted = mark_painted(scale, TSTransform::IDENTITY, 0.0, room);
            assert_eq!(painted, None, "{scale} pixels per point: no mark in {room:?}");
        }
    }
}
