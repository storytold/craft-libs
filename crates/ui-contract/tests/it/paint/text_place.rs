//! `Draw::text` places a run in its rect by the run's alignment, mirrored under right-to-left, and `Draw::mark_within`
//! keeps a mark inside its room.

use craft_theme::{Contrast, Mode, variant::Tone};
use craft_ui::contract::{Common, Component, Cx, PaintUi, Role, Show as _};
use craft_ui::fonts::{FontRef, I18nScripts, SystemFonts, UiFonts, deflated_default_definitions};
use craft_ui::primitives::{DocRun, DocText, Draw, DrawEnv, FlagMark, HAlign, PaintRecord, Span, TextRun, Wrap};
use craft_ui::runtime::env::Direction;
use craft_ui::style::{DataColor, Ink, StyleCx, TypeRole};
use craft_ui::testing::{Fixture, Frames, last_pass_text_layouts, style, trial};
use craft_ui_test_kit::contract::PlainStyle;
use egui::emath::TSTransform;
use egui::epaint::Primitive;
use egui::{Pos2, Rangef, Rect, Response, Shape, Vec2, pos2, vec2};
use std::cell::{Cell, RefCell};
use std::f32::consts::{FRAC_PI_2, FRAC_PI_4};
use std::sync::Arc;

/// The framework's Arabic test face, for the label below.
const ARABIC: &[u8] = include_bytes!("../../fonts/NotoSansArabic-test.ttf");
/// An Arabic label that starts with an alef, a letter as narrow as the pixels a row can be drawn past its width.
const LABEL: &str = "التقسيمات الفرعية";
/// Sizes of the label, as shares of its role's: at some of them its glyphs are as wide as its width rounded up, so they
/// start a pixel before it.
const SIZES: [f32; 5] = [1.0, 1.04, 1.18, 1.25, 1.39];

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
    text_painted(Frames::new(), (scale, view, Direction::Ltr), "?", |draw| draw.mark_within(&TextRun::new("?").rotated(angle), room))
}

/// Where `text`, which `paint` paints on a layer under the given view, shows on the screen at the given pixels per point
/// and in the given direction, or `None` where it is not painted.
fn text_painted(mut frames: Frames, (scale, view, direction): (f32, TSTransform, Direction), text: &str, paint: impl Fn(&Draw<'_>)) -> Option<Rect> {
    let tokens = style::tokens(Mode::Dark, Contrast::Standard);
    frames.pixels_per_point(scale);
    frames.record_paint();
    frames.frame(Vec::new(), |ui| {
        ui.ctx().set_transform_layer(ui.layer_id(), view);
        let record = RefCell::new(PaintRecord::default());
        let env = DrawEnv { tokens: &tokens, direction, ink: Ink::default(), mark: FlagMark::default() };
        paint(&Draw::new(ui.painter(), &record, env));
    });
    let mut paint = frames.take_paint().expect("the frame's paint is kept");
    paint.textures_delta.clear();
    let marks: Vec<_> =
        paint.shapes.into_iter().filter(|clipped| matches!(&clipped.shape, Shape::Text(shown) if shown.galley.text() == text)).collect();
    assert!(marks.len() <= 1, "one text at most: {marks:?}");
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

/// Frames set in the interface face and the Arabic test face.
fn arabic_frames() -> Frames {
    let frames = Frames::new();
    let egui_face = |name: &str| (**deflated_default_definitions().font_data.get(name).expect("an egui default face")).clone();
    UiFonts::new(&I18nScripts)
        .app_face("ui", egui_face("Ubuntu-Light"), &[FontRef::proportional()])
        .app_face("arabic", egui::FontData::from_static(ARABIC), &[FontRef::proportional()])
        .system_fonts(SystemFonts::Off)
        .install(&frames.ctx);
    frames
}

/// The pixels `text`, at `size` times its role's size, shows on in a right-to-left paragraph, and the pixels of the rect it
/// is painted in, both across the screen: the rect starts at `left` and is as wide as the text and `spare` more points.
fn start_shown(scale: f32, view: TSTransform, (text, size): (&str, f32), left: f32, spare: f32) -> (Rangef, Rangef) {
    let room = Cell::new(Rect::NOTHING);
    let shown = text_painted(arabic_frames(), (scale, view, Direction::Rtl), text, |draw| {
        let run = TextRun::new(text).size_scale(size);
        let size = draw.layout(&run, f32::INFINITY).size();
        room.set(Rect::from_min_size(pos2(left, 20.0), size + vec2(spare, 0.0)));
        draw.text(room.get(), &run);
    });
    let edges = (view * room.get()).x_range() * scale;
    (shown.expect("the text").x_range() * scale, Rangef::new(edges.min.round(), edges.max.round()))
}

/// Right-to-left text as wide as its rect shows whole wherever the pixels between the rounded
/// edges of the rect hold it, at any fraction of a pixel the rect starts at, on a layer that is moved or zoomed too.
#[trial]
fn right_to_left_text_that_fits_the_pixels_of_its_rect_shows_whole() {
    let views = [TSTransform::IDENTITY, TSTransform::new(vec2(3.3, -2.6), 1.0), TSTransform::new(vec2(3.3, -2.6), 1.5)];
    for (scale, view) in [1.0, 1.25, 2.0].into_iter().flat_map(|scale| views.map(|view| (scale, view))) {
        let mut held = 0;
        for (size, left) in SIZES.into_iter().flat_map(|size| [20.0, 20.25, 20.5, 20.75].map(|left| (size, left))) {
            let (shown, room) = start_shown(scale, view, (LABEL, size), left, 0.0);
            if shown.span() <= room.span() + 0.02 {
                held += 1;
                let whole = shown.min >= room.min - 0.02 && shown.max <= room.max + 0.02;
                assert!(whole, "{scale} pixels per point, {view:?}, {size} of its size from {left}: {shown:?} is inside {room:?}");
            }
        }
        assert!(held > 0, "{scale} pixels per point, {view:?}: some rects hold the text");
    }
}

/// A right-to-left paragraph that wraps, in a rect as wide as its longest row that starts on a whole pixel, shows the
/// first letter of every row on a zoomed layer: each row moves off the right edge by what its own zoomed glyphs draw past
/// it. Regression: the rows kept the places of the layout without the zoom, whose glyphs reach less far.
#[trial]
fn every_row_of_a_wrapped_right_to_left_paragraph_shows_whole_on_a_zoomed_layer() {
    let paragraph = [LABEL, "الفرعية التقسيمات", LABEL, "التقسيمات", LABEL].join(" ");
    let tokens = style::tokens(Mode::Dark, Contrast::Standard);
    let zooms = [0.75, 1.5, 2.5];
    for (scale, zoom) in [1.0, 1.25, 2.0].into_iter().flat_map(|scale| zooms.map(|zoom| (scale, zoom))) {
        let mut frames = arabic_frames();
        frames.pixels_per_point(scale);
        frames.record_paint();
        for (size, wrap) in SIZES.into_iter().flat_map(|size| [70.0, 120.0].map(|wrap| (size, wrap))) {
            let room = Cell::new(Rect::NOTHING);
            let view = TSTransform::from_scaling(zoom);
            frames.frame(Vec::new(), |ui| {
                ui.ctx().set_transform_layer(ui.layer_id(), view);
                let record = RefCell::new(PaintRecord::default());
                let env = DrawEnv { tokens: &tokens, direction: Direction::Rtl, ink: Ink::default(), mark: FlagMark::default() };
                let draw = Draw::new(ui.painter(), &record, env);
                let run = TextRun::new(&paragraph).size_scale(size).wrap(Wrap::Wrap);
                let layout = draw.layout(&run, wrap);
                let rect = Rect::from_min_size(view.inverse() * pos2(20.0, 20.0), layout.size());
                room.set(view * rect);
                draw.galley(pos2(draw.text_x(rect, &run, &layout), rect.top()), &layout);
            });
            let case = format!("{scale} pixels per point, zoom {zoom}, {size} of its size, wrapped at {wrap}");
            let rows = rows_shown(&mut frames, &paragraph);
            assert!(rows.len() > 1, "{case}: the paragraph wraps");
            let edge = (room.get().right() * scale).round();
            for (row, shown) in rows.iter().enumerate() {
                assert!(shown.max * scale <= edge + 0.02, "{case}: row {row} ends at {} of {edge}", shown.max * scale);
            }
        }
    }
}

/// The mark under a flagged right-to-left paragraph on a zoomed layer spans the letters of each row as painted. Regression:
/// the marks lay where the layout without the zoom has its letters.
#[trial]
fn a_flag_on_a_zoomed_layer_lies_under_the_letters_as_painted() {
    let paragraph = [LABEL, "الفرعية التقسيمات", LABEL].join(" ");
    let tokens = style::tokens(Mode::Dark, Contrast::Standard);
    let mut run = TextRun::new("").wrap(Wrap::Wrap);
    run.spans = vec![Span::new(&paragraph).flag(Tone::Bad)];
    for zoom in [1.3, 1.5, 2.5] {
        let size = Cell::new(0.0);
        let mut frames = arabic_frames();
        frames.record_paint();
        frames.frame(Vec::new(), |ui| {
            ui.ctx().set_transform_layer(ui.layer_id(), TSTransform::from_scaling(zoom));
            let record = RefCell::new(PaintRecord::default());
            let env = DrawEnv { tokens: &tokens, direction: Direction::Rtl, ink: Ink::default(), mark: FlagMark::Straight };
            let layout = Draw::new(ui.painter(), &record, env).text(Rect::from_min_size(pos2(20.0, 20.0), vec2(100.0, 200.0)), &run);
            size.set(layout.galley.job.sections[0].format.font_id.size);
        });
        let mut paint = frames.take_paint().expect("the frame's paint is kept");
        paint.textures_delta.clear();
        let (mut letters, mut marks) = (Vec::new(), Vec::new());
        for clipped in &paint.shapes {
            match &clipped.shape {
                // The frame's shapes are in points of the screen, which are those of the zoomed layout.
                Shape::Text(shown) if shown.galley.text() == paragraph => {
                    let drawn = shown.galley.job.sections[0].format.font_id.size / size.get();
                    assert!((drawn - zoom).abs() < 1e-3, "zoom {zoom}: the text is laid out at the zoom, not at {drawn}");
                    letters.extend(shown.galley.rows.iter().map(|row| {
                        let (left, right) = (row.glyphs.iter().map(|glyph| glyph.pos.x), row.glyphs.iter().map(|glyph| glyph.max_x()));
                        let start = shown.pos.x + row.pos.x;
                        Rangef::new(start + left.fold(f32::INFINITY, f32::min), start + right.fold(f32::NEG_INFINITY, f32::max))
                    }));
                }
                Shape::LineSegment { points, .. } => marks.push(Rangef::new(points[0].x, points[1].x)),
                _ => {}
            }
        }
        assert!(letters.len() > 1, "zoom {zoom}: the paragraph wraps");
        assert_eq!(marks.len(), letters.len(), "zoom {zoom}: one mark a row");
        for (mark, row) in marks.iter().zip(&letters) {
            let off = (mark.min - row.min).abs().max((mark.max - row.max).abs());
            assert!(off < 1e-2, "zoom {zoom}: the mark {mark:?} spans the letters {row:?}");
        }
    }
}

/// Where each row of `text`, painted in the last frame, shows across the screen.
fn rows_shown(frames: &mut Frames, text: &str) -> Vec<Rangef> {
    let mut paint = frames.take_paint().expect("the frame's paint is kept");
    paint.textures_delta.clear();
    let clipped = paint.shapes.iter().find(|clipped| matches!(&clipped.shape, Shape::Text(shown) if shown.galley.text() == text));
    let clipped = clipped.expect("the text is painted");
    let Shape::Text(whole) = &clipped.shape else { return Vec::new() };
    let row_shown = |row: usize| {
        let mut one = whole.clone();
        let galley = Arc::make_mut(&mut one.galley);
        galley.rows = vec![galley.rows[row].clone()];
        let row = egui::epaint::ClippedShape { clip_rect: Rect::EVERYTHING, shape: Shape::Text(one), ..clipped.clone() };
        let meshes = frames.ctx.tessellate(vec![row], paint.pixels_per_point);
        let bounds = meshes.into_iter().filter_map(|primitive| match primitive.primitive {
            Primitive::Mesh(mesh) => Some(mesh.calc_bounds()),
            Primitive::Callback(_) => None,
        });
        bounds.fold(Rect::NOTHING, Rect::union).x_range()
    };
    (0..whole.galley.rows.len()).map(row_shown).collect()
}

/// Text that starts at the right edge of a zoomed layer is laid out at the zoom once a paint, as centered text is, whose
/// place does not depend on its glyphs. A mark that fits its room is laid out once as well.
#[trial]
fn text_on_a_zoomed_layer_is_laid_out_at_the_zoom_once() {
    let rect = Rect::from_min_size(pos2(20.0, 20.0), vec2(200.0, 30.0));
    let laid_out = |paint: &dyn Fn(&Draw<'_>)| {
        let tokens = style::tokens(Mode::Dark, Contrast::Standard);
        let mut frames = arabic_frames();
        frames.frame(Vec::new(), |ui| {
            ui.ctx().set_transform_layer(ui.layer_id(), TSTransform::from_scaling(1.5));
            let record = RefCell::new(PaintRecord::default());
            let env = DrawEnv { tokens: &tokens, direction: Direction::Rtl, ink: Ink::default(), mark: FlagMark::default() };
            paint(&Draw::new(ui.painter(), &record, env));
        });
        last_pass_text_layouts(&frames.ctx)
    };
    let run = |align: HAlign| TextRun::new(LABEL).align(align);
    let doc_runs = [DocRun::new(LABEL, FontRef::proportional(), 14.0, DataColor::new(egui::Color32::BLACK))];
    let doc = |align: HAlign| DocText { align, ..DocText::new(&doc_runs) };
    type Paint<'a> = &'a dyn Fn(&Draw<'_>, HAlign);
    let paints: [(&str, Paint<'_>); 4] = [
        ("text", &|draw, align| drop(draw.text(rect, &run(align)))),
        ("text on a centre line", &|draw, align| drop(draw.text_on_centre_line(rect, &run(align)))),
        ("text on a line", &|draw, align| drop(draw.text_on_line(rect, &run(align), TypeRole::Body))),
        ("document text", &|draw, align| drop(draw.doc(rect, &doc(align)))),
    ];
    for (what, paint) in paints {
        let centered = laid_out(&|draw| paint(draw, HAlign::Center));
        assert!(centered >= 2, "{what}: laid out once for the layout and once at the zoom: {centered}");
        assert_eq!(laid_out(&|draw| paint(draw, HAlign::Start)), centered, "{what}: the start-aligned text is laid out as often");
    }
    let mark = laid_out(&|draw| draw.mark_within(&run(HAlign::Start), Rect::from_min_size(rect.min, Vec2::splat(300.0))));
    assert_eq!(mark, 2, "a mark: once for the layout and once at the zoom");
}

/// Latin text in a right-to-left paragraph reads from the left: where its glyphs reach past both ends of its width, the
/// room before it shows its first letter, and the text does not move into that room for its last one.
#[trial]
fn latin_text_does_not_give_up_its_first_letter_for_its_last() {
    // The hook of the "j" reaches past the start of the width and the arc of the "f" past its end.
    let (shown, room) = start_shown(1.0, TSTransform::IDENTITY, ("jf", 1.0), 20.0, 1.0);
    assert!(shown.span() > room.span(), "the rect is too narrow for both ends: {shown:?} in {room:?}");
    assert!(shown.min >= room.min - 0.02, "the first letter is whole: {shown:?} in {room:?}");
}

/// A turned run does not run along the width of its rect, so the pixels of that width do not move it.
#[trial]
fn a_turned_right_to_left_run_stays_at_its_aligned_place() {
    let places = |angle: f32| {
        let moved = Cell::new(0);
        text_painted(arabic_frames(), (1.0, TSTransform::IDENTITY, Direction::Rtl), LABEL, |draw| {
            let places = SIZES.into_iter().flat_map(|size| [20.0, 20.25, 20.5, 20.75].map(|left| (size, left)));
            let off = places.filter(|&(size, left)| {
                let run = TextRun::new(LABEL).size_scale(size).rotated(angle);
                let layout = draw.layout(&run, f32::INFINITY);
                let rect = Rect::from_min_size(pos2(left, 20.0), layout.size());
                (draw.text_x(rect, &run, &layout) - left).abs() > 0.02
            });
            moved.set(off.count());
        });
        moved.get()
    };
    assert!(places(0.0) > 0, "some upright runs move to the pixels of their rect");
    assert_eq!(places(FRAC_PI_2), 0, "no turned run moves");
}

/// A right-to-left run turned to rise ends with its first letter at the top. The letter shows inside the length of the
/// layout, which is all the room a caller gives the run (a mixer strip's upward name).
#[trial]
fn a_turned_right_to_left_run_keeps_its_first_letter_inside_its_length() {
    let mut longer = 0;
    for (scale, size) in [1.0, 1.25, 2.0].into_iter().flat_map(|scale| SIZES.map(|size| (scale, size))) {
        // On whole pixels at every scale.
        let corner = pos2(40.0, 240.0);
        let length = Cell::new(0.0);
        let shown = text_painted(arabic_frames(), (scale, TSTransform::IDENTITY, Direction::Rtl), LABEL, |draw| {
            let layout = draw.layout(&TextRun::new(LABEL).size_scale(size).rotated(-FRAC_PI_2), f32::INFINITY);
            length.set(layout.size().x);
            draw.galley(corner, &layout);
        });
        let shown = shown.expect("the text");
        let reach = (corner.y - shown.top()) * scale;
        let pixels = (length.get() * scale + 0.01).floor();
        assert!(reach > pixels / 2.0, "{scale} pixels per point, {size} of its size: the run rises {reach} from its corner");
        assert!(reach <= pixels + 0.03, "{scale} pixels per point, {size} of its size: the run reaches {reach} of its {pixels} pixels");
        longer += usize::from(shown.height() * scale > pixels + 0.03);
    }
    assert!(longer > 0, "the glyphs of some runs are longer than the whole pixels of their layout");
}

/// A right-to-left mark on a zoomed layer, whose glyphs start a pixel before its layout, sits in the middle of its room.
#[trial]
fn a_right_to_left_mark_on_a_zoomed_layer_sits_in_the_middle() {
    let room = Rect::from_center_size(pos2(200.0, 120.0), Vec2::splat(300.0));
    let view = TSTransform::from_scaling(2.5);
    for (scale, size) in [1.0, 1.25, 2.0].into_iter().flat_map(|scale| SIZES.map(|size| (scale, size))) {
        let run = TextRun::new(LABEL).size_scale(size);
        let shown = text_painted(arabic_frames(), (scale, view, Direction::Rtl), LABEL, |draw| draw.mark_within(&run, room));
        let off = (shown.expect("the mark").center().x - (view * room).center().x).abs() * scale;
        assert!(off <= 0.52, "{scale} pixels per point, {size} of its size: {off} pixels from the middle");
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
