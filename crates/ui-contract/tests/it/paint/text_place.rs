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
/// under `view`, at `scale` pixels per point: the bounds of its tessellated glyph inside the clip rect.
fn mark_shown(scale: f32, view: TSTransform, angle: f32, room: Rect) -> Rect {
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
    let paint = frames.take_paint().expect("the frame's paint is kept");
    let marks: Vec<_> = paint.shapes.into_iter().filter(|clipped| matches!(&clipped.shape, Shape::Text(text) if text.galley.text() == "?")).collect();
    assert_eq!(marks.len(), 1, "one mark: {marks:?}");
    let shown = frames.ctx.tessellate(marks, paint.pixels_per_point).into_iter().filter_map(|primitive| match primitive.primitive {
        Primitive::Mesh(mesh) => Some(mesh.calc_bounds().intersect(primitive.clip_rect)),
        Primitive::Callback(_) => None,
    });
    shown.fold(Rect::NOTHING, Rect::union)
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

/// A room that holds no whole pixel on either axis is too small for any glyph: the mark is cut to it, so a part of it
/// shows and nothing is painted outside the room.
#[trial]
fn a_mark_in_a_room_smaller_than_a_glyph_is_cut_to_the_room() {
    for scale in [1.0, 1.25, 2.0] {
        let room = Rect::from_min_max(pos2(100.3, 100.3), pos2(101.8, 101.8)) * (1.0 / scale);
        let shown = mark_shown(scale, TSTransform::IDENTITY, 0.0, room);
        assert!(shown.is_positive() && room.expand(0.02 / scale).contains_rect(shown), "{scale}: {shown:?} shows inside {room:?}");
    }
}
