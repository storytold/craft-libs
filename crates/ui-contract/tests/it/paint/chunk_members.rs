//! The test fixtures read a paint chunk's members where egui draws them: each member moves by its own transform after
//! the chunk's and shows only inside its own clip rect within the chunk's.

use craft_ui::testing::{Fixture, Frames, trial};
use egui::emath::TSTransform;
use egui::epaint::{ClippedShape, PaintCallback};
use egui::{Color32, FontId, Rect, Shape, Ui, Vec2, pos2, vec2};
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

const FILL: Color32 = Color32::from_rgb(200, 40, 40);
const BOX: Rect = Rect { min: pos2(10.0, 10.0), max: pos2(30.0, 20.0) };
/// The member's own clip rect, narrower than the window on the left.
const MEMBER_CLIP: Rect = Rect { min: pos2(80.0, 0.0), max: pos2(390.0, 290.0) };
const TEXT_AT: egui::Pos2 = pos2(10.0, 30.0);

thread_local! {
    /// The text run's size as laid out, before the member's transform.
    static LAID_OUT: Cell<Vec2> = const { Cell::new(Vec2::ZERO) };
}

fn moved() -> TSTransform {
    TSTransform::new(vec2(40.0, 30.0), 2.0)
}

/// Paints one chunk whose members, a filled box and a text run, carry their own transform and clip rect.
fn paint_chunk(ui: &mut Ui) {
    let galley = ui.painter().layout_no_wrap("chunk".to_owned(), FontId::proportional(14.0), Color32::WHITE);
    LAID_OUT.set(galley.rect.size());
    let members = [Shape::rect_filled(BOX, 0.0, FILL), Shape::galley(TEXT_AT, galley, Color32::WHITE)].map(|shape| ClippedShape {
        clip_rect: MEMBER_CLIP,
        shape,
        transform_after_tessellation: moved(),
    });
    ui.painter().add(Shape::PaintChunk(Arc::from(members)));
}

/// Where the box is drawn: moved, then cut to the member's clip rect.
fn drawn_box() -> Rect {
    (moved() * BOX).intersect(MEMBER_CLIP)
}

fn the_box(shapes: &[Shape]) -> Rect {
    let boxes: Vec<Rect> =
        shapes.iter().filter(|shape| matches!(shape, Shape::Rect(rect) if rect.fill == FILL)).map(Shape::visual_bounding_rect).collect();
    assert_eq!(boxes.len(), 1, "one box is painted: {boxes:?}");
    boxes[0]
}

#[trial]
fn a_fixture_reads_a_chunk_member_through_its_own_transform_and_clip() {
    let mut fixture = Fixture::new(paint_chunk);
    fixture.settle();

    let clipped = fixture.frame_clipped_shapes();
    let boxes: Vec<(Rect, Rect)> = clipped
        .iter()
        .filter(|(_, shape)| matches!(shape, Shape::Rect(rect) if rect.fill == FILL))
        .map(|(clip, shape)| (*clip, shape.visual_bounding_rect()))
        .collect();
    assert_eq!(boxes.len(), 1, "one box is painted: {boxes:?}");
    let (clip, bounds) = boxes[0];
    assert_eq!(bounds, moved() * BOX, "frame_clipped_shapes: the box moves by the member's transform");
    assert!(MEMBER_CLIP.contains_rect(clip), "frame_clipped_shapes: the clip {clip:?} is within the member's");

    assert_eq!(the_box(&fixture.frame_shapes()), moved() * BOX, "frame_shapes: the box moves by the member's transform");

    fixture.frame(Vec::new());
    assert!(fixture.shape_bounds().contains(&drawn_box()), "shape_bounds holds the drawn box {:?}: {:?}", drawn_box(), fixture.shape_bounds());
    let text = fixture.texts().iter().find(|text| text.text == "chunk").expect("the text run is painted");
    assert_eq!(text.rect.min, moved() * TEXT_AT, "texts: the run moves by the member's transform");
    assert_eq!(text.rect.size(), LAID_OUT.get() * moved().scaling, "texts: the run scales by the member's transform");
    assert!(
        text.baseline > text.rect.min.y && text.baseline < text.rect.max.y,
        "texts: the baseline {} lies in the run {:?}",
        text.baseline,
        text.rect
    );
    assert!(MEMBER_CLIP.contains_rect(text.clip), "texts: the clip {:?} is within the member's", text.clip);
}

#[trial]
fn frames_read_a_chunk_member_through_its_own_transform() {
    let mut frames = Frames::new();
    let shapes = frames.frame_shapes(paint_chunk);
    assert_eq!(the_box(&shapes), moved() * BOX, "the box moves by the member's transform");
}

/// The clip rect of the outer chunk that holds the nested one, inside the window. It cuts the drawn box on the right,
/// and the member's clip cuts it on the left.
const PARENT_CLIP: Rect = Rect { min: pos2(50.0, 20.0), max: pos2(140.0, 250.0) };

fn parent() -> TSTransform {
    TSTransform::new(vec2(5.0, 8.0), 1.5)
}

/// Paints the chunk of [`paint_chunk`] as the only member of an outer chunk with its own transform and clip rect.
fn paint_nested_chunk(ui: &mut Ui) {
    let galley = ui.painter().layout_no_wrap("chunk".to_owned(), FontId::proportional(14.0), Color32::WHITE);
    LAID_OUT.set(galley.rect.size());
    let members = [Shape::rect_filled(BOX, 0.0, FILL), Shape::galley(TEXT_AT, galley, Color32::WHITE)].map(|shape| ClippedShape {
        clip_rect: MEMBER_CLIP,
        shape,
        transform_after_tessellation: moved(),
    });
    let inner = ClippedShape { clip_rect: PARENT_CLIP, shape: Shape::PaintChunk(Arc::from(members)), transform_after_tessellation: parent() };
    ui.painter().add(Shape::PaintChunk(Arc::from([inner])));
}

/// The nested members' transform: the member's first, then the outer chunk's.
fn composed() -> TSTransform {
    parent() * moved()
}

/// The nested members' clip: the member's clip, moved by the outer chunk's transform, within the outer chunk's clip.
fn composed_clip() -> Rect {
    PARENT_CLIP.intersect(parent() * MEMBER_CLIP)
}

#[trial]
fn a_fixture_reads_a_nested_chunk_member_through_both_transforms_and_clips() {
    let mut fixture = Fixture::new(paint_nested_chunk);
    fixture.settle();

    let clipped = fixture.frame_clipped_shapes();
    let boxes: Vec<(Rect, Rect)> = clipped
        .iter()
        .filter(|(_, shape)| matches!(shape, Shape::Rect(rect) if rect.fill == FILL))
        .map(|(clip, shape)| (*clip, shape.visual_bounding_rect()))
        .collect();
    assert_eq!(boxes.len(), 1, "one box is painted: {boxes:?}");
    let (clip, bounds) = boxes[0];
    assert_eq!(bounds, composed() * BOX, "frame_clipped_shapes: the box moves by the member's transform, then the outer chunk's");
    assert_eq!(clip, composed_clip(), "frame_clipped_shapes: the clip is the member's within the outer chunk's");

    assert_eq!(the_box(&fixture.frame_shapes()), composed() * BOX, "frame_shapes: the box moves by both transforms");

    fixture.frame(Vec::new());
    let drawn = (composed() * BOX).intersect(composed_clip());
    assert!(fixture.shape_bounds().contains(&drawn), "shape_bounds holds the drawn box {drawn:?}: {:?}", fixture.shape_bounds());
    let text = fixture.texts().iter().find(|text| text.text == "chunk").expect("the text run is painted");
    assert_eq!(text.rect.min, composed() * TEXT_AT, "texts: the run moves by both transforms");
    assert_eq!(text.rect.size(), LAID_OUT.get() * composed().scaling, "texts: the run scales by both transforms");
    assert_eq!(text.clip, composed_clip(), "texts: the clip is the member's within the outer chunk's");
}

#[trial]
fn nested_chunk_members_under_negative_parent_scales_are_not_reported() {
    let parent = TSTransform::new(vec2(180.0, 160.0), -2.0);
    let parent_clip = Rect::from_min_max(pos2(115.0, 105.0), pos2(160.0, 145.0));
    let member_clip = Rect::from_min_max(pos2(15.0, 5.0), pos2(45.0, 40.0));
    let transformed_clip = Rect::from_two_pos(parent * member_clip.min, parent * member_clip.max);
    let expected_clip = parent_clip.intersect(transformed_clip);
    for (member_scale, member_at) in [(-0.5, vec2(40.0, 30.0)), (0.5, vec2(15.0, 10.0))] {
        let member = TSTransform::new(member_at, member_scale);
        let composed = parent * member;
        let bounds = Rect::from_two_pos(composed * BOX.min, composed * BOX.max);
        let overlap = bounds.intersect(expected_clip);
        assert!(overlap.is_positive(), "the composed box {bounds:?} overlaps the clip {expected_clip:?}");
        let paint = move |ui: &mut Ui| {
            let galley = ui.painter().layout_no_wrap("chunk".to_owned(), FontId::proportional(14.0), Color32::WHITE);
            let members = [Shape::rect_filled(BOX, 0.0, FILL), Shape::galley(TEXT_AT, galley, Color32::WHITE)].map(|shape| ClippedShape {
                clip_rect: member_clip,
                shape,
                transform_after_tessellation: member,
            });
            let inner = ClippedShape { clip_rect: parent_clip, shape: Shape::PaintChunk(Arc::from(members)), transform_after_tessellation: parent };
            ui.painter().add(Shape::PaintChunk(Arc::from([inner])));
        };
        let mut fixture = Fixture::new(paint);
        fixture.settle();

        assert!(expected_clip.is_positive());
        assert!(!fixture.shape_bounds().iter().any(|reported| reported.intersects(overlap)), "{:?}", fixture.shape_bounds());
        assert!(!fixture.texts().iter().any(|text| text.text == "chunk"));

        for shapes in
            [fixture.frame_shapes(), fixture.frame_clipped_shapes().into_iter().map(|(_, shape)| shape).collect(), Frames::new().frame_shapes(paint)]
        {
            assert!(!shapes.iter().any(|shape| matches!(shape, Shape::Rect(rect) if rect.fill == FILL)));
            assert!(!shapes.iter().any(|shape| matches!(shape, Shape::Text(text) if text.galley.job.text == "chunk")));
        }
    }
}

#[trial]
fn chunk_members_with_empty_effective_clips_are_not_reported() {
    let parent_clip = Rect::from_min_max(pos2(20.0, 20.0), pos2(120.0, 120.0));
    for member_clip in [
        Rect::NOTHING,
        Rect::from_min_max(pos2(120.0, 20.0), pos2(200.0, 200.0)),
        Rect::from_min_max(pos2(20.0, 120.0), pos2(200.0, 200.0)),
        Rect::from_min_max(pos2(120.0, 120.0), pos2(200.0, 200.0)),
        Rect::from_min_max(pos2(130.0, 20.0), pos2(200.0, 200.0)),
    ] {
        let hidden_bounds = parent_clip.intersect(member_clip);
        let mut fixture = Fixture::new(move |ui| {
            let galley = ui.painter().layout_no_wrap("hidden".to_owned(), FontId::proportional(14.0), Color32::WHITE);
            let members = [
                Shape::rect_filled(Rect::from_min_max(egui::Pos2::ZERO, pos2(200.0, 200.0)), 0.0, FILL),
                Shape::galley(TEXT_AT, galley, Color32::WHITE),
            ]
            .map(|shape| ClippedShape { clip_rect: member_clip, shape, transform_after_tessellation: TSTransform::IDENTITY });
            let inner = ClippedShape {
                clip_rect: parent_clip,
                shape: Shape::PaintChunk(Arc::from(members)),
                transform_after_tessellation: TSTransform::IDENTITY,
            };
            ui.painter().add(Shape::PaintChunk(Arc::from([inner])));
            ui.painter().text(pos2(30.0, 40.0), egui::Align2::LEFT_TOP, "visible", FontId::proportional(14.0), Color32::WHITE);
        });
        fixture.settle();

        assert!(!fixture.shape_bounds().contains(&hidden_bounds));
        assert!(!fixture.texts().iter().any(|text| text.text == "hidden"));
        assert!(fixture.texts().iter().any(|text| text.text == "visible"));
        for shapes in [fixture.frame_shapes(), fixture.frame_clipped_shapes().into_iter().map(|(_, shape)| shape).collect()] {
            assert!(!shapes.iter().any(|shape| matches!(shape, Shape::Rect(rect) if rect.fill == FILL)));
            assert!(!shapes.iter().any(|shape| matches!(shape, Shape::Text(text) if text.galley.job.text == "hidden")));
            assert!(shapes.iter().any(|shape| matches!(shape, Shape::Text(text) if text.galley.job.text == "visible")));
        }
    }
}

#[trial]
fn positively_scaled_chunk_members_outside_their_clip_are_not_reported() {
    let transform = TSTransform::new(vec2(400.0, 0.0), 2.0);
    let paint = move |ui: &mut Ui| {
        let member = ClippedShape { clip_rect: MEMBER_CLIP, shape: Shape::rect_filled(BOX, 0.0, FILL), transform_after_tessellation: transform };
        ui.painter().add(Shape::PaintChunk(Arc::from([member])));
        ui.painter().text(pos2(30.0, 40.0), egui::Align2::LEFT_TOP, "visible", FontId::proportional(14.0), Color32::WHITE);
    };
    let mut fixture = Fixture::new(paint);
    fixture.settle();

    assert!(!fixture.shape_bounds().contains(&(transform * BOX)));
    assert!(fixture.texts().iter().any(|text| text.text == "visible"));
    for shapes in
        [fixture.frame_shapes(), fixture.frame_clipped_shapes().into_iter().map(|(_, shape)| shape).collect(), Frames::new().frame_shapes(paint)]
    {
        assert!(!shapes.iter().any(|shape| matches!(shape, Shape::Rect(rect) if rect.fill == FILL)));
        assert!(shapes.iter().any(|shape| matches!(shape, Shape::Text(text) if text.galley.job.text == "visible")));
    }
}

#[trial]
fn inverted_source_bounds_are_not_reported() {
    for bounds in [
        Rect::from_min_max(pos2(140.0, 100.0), pos2(100.0, 140.0)),
        Rect::from_min_max(pos2(100.0, 140.0), pos2(140.0, 100.0)),
        Rect::from_min_max(pos2(140.0, 140.0), pos2(100.0, 100.0)),
    ] {
        let mut fixture = Fixture::new(move |ui| {
            ui.painter().add(Shape::rect_filled(bounds, 0.0, FILL));
            ui.painter().add(Shape::rect_filled(BOX, 0.0, FILL));
        });
        fixture.settle();

        assert!(fixture.shape_bounds().contains(&BOX));
        assert!(!fixture.shape_bounds().contains(&Rect::from_two_pos(bounds.min, bounds.max)));
    }

    let bounds = Rect::from_min_max(pos2(140.0, 140.0), pos2(100.0, 100.0));
    let transform = TSTransform::new(vec2(300.0, 300.0), -1.0);
    let clip = Rect::from_min_max(pos2(150.0, 150.0), pos2(210.0, 210.0));
    let drawn = transform * bounds;
    let paint = move |ui: &mut Ui| {
        let member = ClippedShape { clip_rect: clip, shape: Shape::rect_filled(bounds, 0.0, FILL), transform_after_tessellation: transform };
        ui.painter().add(Shape::PaintChunk(Arc::from([member])));
        ui.painter().add(Shape::rect_filled(BOX, 0.0, FILL));
    };
    let mut fixture = Fixture::new(paint);
    fixture.settle();

    assert!(drawn.is_positive());
    assert!(clip.contains_rect(drawn));
    assert!(fixture.shape_bounds().contains(&BOX));
    assert!(!fixture.shape_bounds().contains(&drawn));
    for shapes in
        [fixture.frame_shapes(), fixture.frame_clipped_shapes().into_iter().map(|(_, shape)| shape).collect(), Frames::new().frame_shapes(paint)]
    {
        assert_eq!(the_box(&shapes), BOX);
    }
}

#[trial]
fn positively_transformed_text_outside_its_clip_is_not_reported() {
    for transform in [TSTransform::from_translation(vec2(400.0, 0.0)), TSTransform::from_scaling(20.0)] {
        let mut fixture = Fixture::new(move |ui| {
            let galley = ui.painter().layout_no_wrap("shared".to_owned(), FontId::proportional(14.0), Color32::WHITE);
            let hidden = ClippedShape {
                clip_rect: MEMBER_CLIP,
                shape: Shape::galley(TEXT_AT, galley.clone(), Color32::WHITE),
                transform_after_tessellation: transform,
            };
            assert!(tessellated(hidden.clone()).is_empty());
            ui.painter().add(Shape::PaintChunk(Arc::from([hidden])));
            ui.painter().galley(TEXT_AT, galley, Color32::WHITE);
        });
        fixture.settle();

        let texts: Vec<_> = fixture.texts().iter().filter(|text| text.text == "shared").collect();
        assert_eq!(texts.len(), 1);
        assert_eq!(texts[0].rect.min, TEXT_AT);
        for shapes in [fixture.frame_shapes(), fixture.frame_clipped_shapes().into_iter().map(|(_, shape)| shape).collect()] {
            let texts: Vec<_> = shapes.iter().filter_map(|shape| if let Shape::Text(text) = shape { Some(text) } else { None }).collect();
            assert_eq!(texts.len(), 1);
            assert_eq!(texts[0].pos, TEXT_AT);
        }
    }
}

#[trial]
fn transformed_meshes_outside_the_clip_are_not_reported_without_coarse_culling() {
    let options = egui::epaint::TessellationOptions { coarse_tessellation_culling: false, ..Default::default() };
    let transform = TSTransform::from_translation(vec2(400.0, 0.0));
    let member = ClippedShape { clip_rect: MEMBER_CLIP, shape: Shape::rect_filled(BOX, 0.0, FILL), transform_after_tessellation: transform };
    let expected = tessellated_with_options(member.clone(), options);
    assert_eq!(expected.len(), 1, "egui produces a mesh before renderer clipping");
    assert!(!expected[0].is_positive());
    let paint = move |ui: &mut Ui| {
        ui.ctx().tessellation_options_mut(|current| *current = options);
        ui.painter().add(Shape::PaintChunk(Arc::from([member.clone()])));
    };
    let mut fixture = Fixture::new(paint.clone());
    fixture.settle();

    assert!(!fixture.shape_bounds().contains(&expected[0]));
    for shapes in
        [fixture.frame_shapes(), fixture.frame_clipped_shapes().into_iter().map(|(_, shape)| shape).collect(), Frames::new().frame_shapes(paint)]
    {
        assert!(!shapes.iter().any(|shape| matches!(shape, Shape::Rect(rect) if rect.fill == FILL)));
    }
}

#[trial]
fn mirrored_bands_keep_ordered_samples_and_vertical_ranges() {
    let transform = TSTransform::new(vec2(300.0, 300.0), -1.0);
    let clip = Rect::from_min_max(pos2(100.0, 100.0), pos2(260.0, 260.0));
    let source = egui::epaint::BandShape::filled(
        vec![
            egui::epaint::BandPoint::new(80.0, 80.0..=140.0),
            egui::epaint::BandPoint::new(120.0, 90.0..=160.0),
            egui::epaint::BandPoint::new(160.0, 100.0..=150.0),
        ],
        FILL,
    );
    let options = egui::epaint::TessellationOptions { coarse_tessellation_culling: false, feathering: false, ..Default::default() };
    let member = ClippedShape { clip_rect: clip, shape: Shape::Band(source.clone()), transform_after_tessellation: transform };
    let expected = tessellated_with_options(member.clone(), options);
    assert_eq!(expected.len(), 1);
    assert!(expected[0].is_positive());
    let paint = move |ui: &mut Ui| {
        ui.ctx().tessellation_options_mut(|current| *current = options);
        ui.painter().add(Shape::PaintChunk(Arc::from([member.clone()])));
    };
    let mut fixture = Fixture::new(paint.clone());
    fixture.settle();

    for shapes in
        [fixture.frame_shapes(), fixture.frame_clipped_shapes().into_iter().map(|(_, shape)| shape).collect(), Frames::new().frame_shapes(paint)]
    {
        let bands: Vec<_> = shapes.iter().filter_map(|shape| if let Shape::Band(band) = shape { Some(band) } else { None }).collect();
        assert_eq!(bands.len(), 1);
        let band = bands[0];
        assert!(band.points.windows(2).all(|pair| pair[0].x < pair[1].x));
        for (point, original) in band.points.iter().zip(source.points.iter().rev()) {
            assert!(point.y.min <= point.y.max);
            assert_eq!(pos2(point.x, point.y.min), transform * pos2(original.x, original.y.max));
            assert_eq!(pos2(point.x, point.y.max), transform * pos2(original.x, original.y.min));
        }
        assert_eq!(band.visual_bounding_rect().intersect(clip), expected[0]);
        assert_eq!(tessellated_with_options(ClippedShape::new(clip, Shape::Band(band.clone())), options), expected);
    }
}

#[trial]
fn mirrored_text_has_ordered_layout_bounds_and_preserves_glyph_positions() {
    let transform = TSTransform::new(vec2(300.0, 300.0), -2.0);
    let clip = Rect::from_min_max(pos2(0.0, 0.0), pos2(400.0, 300.0));
    let options = egui::epaint::TessellationOptions { coarse_tessellation_culling: false, round_text_to_pixels: false, ..Default::default() };
    let mut fixture = Fixture::new(move |ui| {
        ui.ctx().tessellation_options_mut(|current| *current = options);
        let galley = ui.painter().layout_no_wrap("first\nsecond".to_owned(), FontId::proportional(14.0), Color32::WHITE);
        let members = [TSTransform::IDENTITY, transform].map(|transform| ClippedShape {
            clip_rect: clip,
            shape: Shape::galley(TEXT_AT, galley.clone(), Color32::WHITE),
            transform_after_tessellation: transform,
        });
        ui.painter().add(Shape::PaintChunk(Arc::from(members)));
    });
    fixture.settle();

    for shapes in [fixture.frame_shapes(), fixture.frame_clipped_shapes().into_iter().map(|(_, shape)| shape).collect()] {
        let texts: Vec<_> = shapes.iter().filter_map(|shape| if let Shape::Text(text) = shape { Some(text) } else { None }).collect();
        assert_eq!(texts.len(), 2);
        let (original, mirrored) = (texts[0], texts[1]);
        let expected = tessellated_with_options(
            ClippedShape { clip_rect: clip, shape: Shape::Text(original.clone()), transform_after_tessellation: transform },
            options,
        );
        assert_eq!(expected.len(), 1);
        assert!(expected[0].is_positive());
        assert!(mirrored.galley.rect.is_positive());
        assert_eq!(mirrored.galley.size(), original.galley.size() * transform.scaling.abs());
        let reported = fixture.texts().iter().find(|text| text.rect.max == mirrored.pos).expect("the mirrored text is reported");
        assert_eq!(mirrored.galley.rect.translate(mirrored.pos.to_vec2()), reported.rect);
        for (row, source) in mirrored.galley.rows.iter().zip(&original.galley.rows) {
            for (glyph, original_glyph) in row.row.glyphs.iter().zip(&source.row.glyphs) {
                let expected = transform.scaling * original_glyph.logical_rect().translate(source.pos.to_vec2());
                let actual = glyph.logical_rect().translate(row.pos.to_vec2());
                assert!(actual.min.distance(expected.max) < 0.001);
                assert!(actual.max.distance(expected.min) < 0.001);
            }
            for (vertex, original_vertex) in row.visuals.mesh.vertices.iter().zip(&source.visuals.mesh.vertices) {
                let expected = (source.pos + original_vertex.pos.to_vec2()) * transform.scaling;
                assert!((row.pos + vertex.pos.to_vec2()).distance(expected) < 0.001);
            }
        }
        assert_eq!(tessellated_with_options(ClippedShape::new(clip, Shape::Text(mirrored.clone())), options), expected);
    }
}

#[trial]
fn mirrored_rectangles_move_asymmetric_radii_to_opposite_corners() {
    let transform = TSTransform::new(vec2(300.0, 300.0), -1.0);
    let clip = Rect::from_min_max(pos2(100.0, 100.0), pos2(260.0, 260.0));
    let radius = egui::CornerRadius { nw: 24, ne: 0, sw: 0, se: 0 };
    let source = Shape::rect_filled(Rect::from_min_max(pos2(80.0, 80.0), pos2(160.0, 160.0)), radius, FILL);
    let member = ClippedShape { clip_rect: clip, shape: source, transform_after_tessellation: transform };
    let options = egui::epaint::TessellationOptions { coarse_tessellation_culling: false, feathering: false, ..Default::default() };
    let positions = |shape| {
        egui::epaint::Tessellator::new(1.0, options, [1, 1], Vec::new())
            .tessellate_shapes(vec![shape])
            .into_iter()
            .flat_map(|primitive| match primitive.primitive {
                egui::epaint::Primitive::Mesh(mesh) => mesh.vertices.into_iter().map(|vertex| vertex.pos).collect::<Vec<_>>(),
                egui::epaint::Primitive::Callback(_) => Vec::new(),
            })
            .collect::<Vec<_>>()
    };
    let expected = positions(member.clone());
    assert!(!expected.is_empty());
    let paint = move |ui: &mut Ui| {
        ui.ctx().tessellation_options_mut(|current| *current = options);
        ui.painter().add(Shape::PaintChunk(Arc::from([member.clone()])));
    };
    let mut fixture = Fixture::new(paint.clone());
    fixture.settle();

    for shapes in
        [fixture.frame_shapes(), fixture.frame_clipped_shapes().into_iter().map(|(_, shape)| shape).collect(), Frames::new().frame_shapes(paint)]
    {
        let rects: Vec<_> = shapes.iter().filter_map(|shape| if let Shape::Rect(rect) = shape { Some(rect) } else { None }).collect();
        assert_eq!(rects.len(), 1);
        let rect = rects[0];
        assert_eq!(rect.corner_radius, egui::CornerRadius { nw: radius.se, ne: radius.sw, sw: radius.ne, se: radius.nw });
        let actual = positions(ClippedShape::new(clip, Shape::Rect(rect.clone())));
        assert_eq!(actual.len(), expected.len());
        for point in &expected {
            assert!(actual.iter().any(|actual| actual.distance(*point) < 0.001), "the transformed outline contains {point:?}");
        }
    }
}

#[trial]
fn negatively_scaled_callbacks_with_inverted_source_bounds_are_reported() {
    let bounds = Rect::from_min_max(pos2(140.0, 140.0), pos2(100.0, 100.0));
    let transform = TSTransform::new(vec2(300.0, 300.0), -1.0);
    let clip = Rect::from_min_max(pos2(170.0, 150.0), pos2(210.0, 210.0));
    let drawn = transform * bounds;
    let paint = move |ui: &mut Ui| {
        let member = ClippedShape {
            clip_rect: clip,
            shape: Shape::Callback(PaintCallback { rect: bounds, callback: Arc::new(()) }),
            transform_after_tessellation: transform,
        };
        ui.painter().add(Shape::PaintChunk(Arc::from([member])));
    };
    let mut fixture = Fixture::new(paint);
    fixture.settle();

    assert!(drawn.is_positive());
    let callbacks: Vec<_> = fixture
        .frame_clipped_shapes()
        .into_iter()
        .filter_map(|(clip, shape)| if let Shape::Callback(callback) = shape { Some((clip, callback.rect)) } else { None })
        .collect();
    assert_eq!(callbacks.len(), 1);
    let (actual_clip, actual_bounds) = callbacks[0];
    assert_eq!(actual_bounds, drawn);
    assert_eq!(actual_clip, clip);

    fixture.frame(Vec::new());
    assert!(fixture.shape_bounds().contains(&actual_bounds.intersect(actual_clip)));
    for shapes in [fixture.frame_shapes(), Frames::new().frame_shapes(paint)] {
        let callbacks: Vec<_> =
            shapes.iter().filter_map(|shape| if let Shape::Callback(callback) = shape { Some(callback.rect) } else { None }).collect();
        assert_eq!(callbacks, vec![drawn]);
    }
}

#[trial]
fn negatively_scaled_chunk_members_are_not_reported_in_shape_bounds() {
    let transform = TSTransform::new(vec2(180.0, 160.0), -2.0);
    let clip = Rect::from_min_max(pos2(130.0, 0.0), pos2(170.0, 180.0));
    let stroke = egui::Stroke::new(3.0, FILL);
    let box_shape = Shape::rect_stroke(BOX, 0.0, stroke, egui::StrokeKind::Outside);
    let bounds = box_shape.visual_bounding_rect();
    let drawn = Rect::from_two_pos(transform * bounds.min, transform * bounds.max).intersect(clip);
    let paint = move |ui: &mut Ui| {
        let galley = ui.painter().layout_no_wrap("hidden".to_owned(), FontId::proportional(14.0), Color32::WHITE);
        let members = [box_shape.clone(), Shape::galley(TEXT_AT, galley, Color32::WHITE)].map(|shape| ClippedShape {
            clip_rect: clip,
            shape,
            transform_after_tessellation: transform,
        });
        ui.painter().add(Shape::PaintChunk(Arc::from(members)));
        ui.painter().add(Shape::rect_filled(BOX, 0.0, FILL));
    };
    let mut fixture = Fixture::new(paint.clone());
    fixture.settle();

    assert!(drawn.is_positive());
    assert!(fixture.shape_bounds().contains(&BOX));
    assert!(!fixture.shape_bounds().contains(&drawn));
    assert!(!fixture.texts().iter().any(|text| text.text == "hidden"));
    for shapes in
        [fixture.frame_shapes(), fixture.frame_clipped_shapes().into_iter().map(|(_, shape)| shape).collect(), Frames::new().frame_shapes(paint)]
    {
        assert_eq!(the_box(&shapes), BOX);
        assert!(!shapes.iter().any(|shape| matches!(shape, Shape::Rect(rect) if rect.stroke == stroke)));
        assert!(!shapes.iter().any(|shape| matches!(shape, Shape::Text(text) if text.galley.job.text == "hidden")));
    }
}

/// The rects egui's tessellator fills for `shape`, each cut to its primitive's clip rect.
fn tessellated(shape: ClippedShape) -> Vec<Rect> {
    tessellated_with_options(shape, egui::epaint::TessellationOptions::default())
}

fn tessellated_with_options(shape: ClippedShape, options: egui::epaint::TessellationOptions) -> Vec<Rect> {
    let mut tessellator = egui::epaint::Tessellator::new(1.0, options, [1, 1], Vec::new());
    tessellator
        .tessellate_shapes(vec![shape])
        .into_iter()
        .filter_map(|primitive| match primitive.primitive {
            egui::epaint::Primitive::Mesh(mesh) => Some(mesh.calc_bounds().intersect(primitive.clip_rect)),
            egui::epaint::Primitive::Callback(_) => None,
        })
        .collect()
}

#[trial]
fn mirrored_chunk_members_preserve_radii_and_stroke_widths() {
    let transform = TSTransform::new(vec2(480.0, 480.0), -2.0);
    let clip = Rect::from_min_max(pos2(200.0, 200.0), pos2(240.0, 240.0));
    for source in [
        Shape::circle_filled(pos2(120.0, 120.0), 80.0, FILL),
        Shape::line_segment([pos2(80.0, 80.0), pos2(160.0, 160.0)], egui::Stroke::new(3.0, FILL)),
    ] {
        let chunk = Shape::PaintChunk(Arc::from([ClippedShape { clip_rect: clip, shape: source.clone(), transform_after_tessellation: transform }]));
        let expected =
            tessellated(ClippedShape { clip_rect: Rect::EVERYTHING, shape: chunk.clone(), transform_after_tessellation: TSTransform::IDENTITY });
        assert_eq!(expected, vec![clip], "egui draws the mirrored member");
        let paint = move |ui: &mut Ui| {
            ui.painter().add(chunk.clone());
        };
        let mut fixture = Fixture::new(paint.clone());
        fixture.settle();
        assert!(fixture.shape_bounds().contains(&expected[0]));
        for shapes in [
            fixture.frame_shapes(),
            fixture.frame_clipped_shapes().into_iter().map(|(_, shape)| shape).collect(),
            Frames::new().frame_shapes(paint.clone()),
        ] {
            let members: Vec<_> = shapes
                .iter()
                .filter(|shape| {
                    matches!(shape, Shape::Circle(circle) if circle.fill == FILL)
                        || matches!(shape, Shape::LineSegment { stroke, .. } if stroke.color == FILL)
                })
                .collect();
            assert_eq!(members.len(), 1);
            let member = members[0];
            match (&source, member) {
                (Shape::Circle(source), Shape::Circle(circle)) => {
                    assert_eq!(circle.center, transform * source.center);
                    assert_eq!(circle.radius, source.radius * transform.scaling.abs());
                    assert!(circle.radius > 0.0);
                }
                (Shape::LineSegment { points: source_points, stroke: source_stroke }, Shape::LineSegment { points, stroke }) => {
                    assert_eq!(*points, source_points.map(|point| transform * point));
                    assert_eq!(stroke.width, source_stroke.width * transform.scaling.abs());
                    assert!(stroke.width > 0.0);
                }
                _ => panic!("the fixture preserves the member's shape type"),
            }
            assert!(member.visual_bounding_rect().is_positive());
            assert_eq!(member.visual_bounding_rect().intersect(clip), expected[0]);
        }
        let members: Vec<_> = fixture
            .frame_clipped_shapes()
            .into_iter()
            .filter(|(_, shape)| {
                matches!(shape, Shape::Circle(circle) if circle.fill == FILL)
                    || matches!(shape, Shape::LineSegment { stroke, .. } if stroke.color == FILL)
            })
            .map(|(clip, shape)| (clip, shape.visual_bounding_rect().intersect(clip)))
            .collect();
        assert_eq!(members, vec![(clip, expected[0])]);
    }
}

#[trial]
fn mirrored_rotated_ellipses_follow_chunk_culling_with_parallel_tessellation() {
    let transform = TSTransform::new(vec2(300.0, 300.0), -1.0);
    let clip = Rect::from_min_max(pos2(150.0, 150.0), pos2(210.0, 210.0));
    for parallel in [false, true] {
        for (radius, visible) in [(vec2(80.0, 10.0), false), (vec2(80.0, 80.0), true)] {
            let ellipse = egui::epaint::EllipseShape {
                center: pos2(120.0, 120.0),
                radius,
                fill: FILL,
                stroke: egui::Stroke::NONE,
                angle: std::f32::consts::FRAC_PI_2,
            };
            let chunk = Shape::PaintChunk(Arc::from([ClippedShape {
                clip_rect: clip,
                shape: Shape::Ellipse(ellipse),
                transform_after_tessellation: transform,
            }]));
            let options = egui::epaint::TessellationOptions { parallel_tessellation: parallel, ..Default::default() };
            let expected = tessellated_with_options(
                ClippedShape { clip_rect: Rect::EVERYTHING, shape: chunk.clone(), transform_after_tessellation: TSTransform::IDENTITY },
                options,
            );
            assert_eq!(!expected.is_empty(), visible, "egui chunk culling with parallel tessellation {parallel}");
            let paint = move |ui: &mut Ui| {
                ui.ctx().tessellation_options_mut(|options| options.parallel_tessellation = parallel);
                ui.painter().add(chunk.clone());
            };
            let mut fixture = Fixture::new(paint.clone());
            fixture.settle();
            let bounds = Rect::from_two_pos(transform * ellipse.visual_bounding_rect().min, transform * ellipse.visual_bounding_rect().max);
            assert_eq!(fixture.shape_bounds().contains(&bounds.intersect(clip)), visible);
            for shapes in [
                fixture.frame_shapes(),
                fixture.frame_clipped_shapes().into_iter().map(|(_, shape)| shape).collect(),
                Frames::new().frame_shapes(paint.clone()),
            ] {
                let ellipses: Vec<_> = shapes.iter().filter(|shape| matches!(shape, Shape::Ellipse(ellipse) if ellipse.fill == FILL)).collect();
                assert_eq!(!ellipses.is_empty(), visible, "fixture chunk culling with parallel tessellation {parallel}");
                if visible {
                    assert_eq!(ellipses.len(), 1);
                    assert_eq!(ellipses[0].visual_bounding_rect().intersect(clip), expected[0]);
                }
            }
        }
    }
}

#[trial]
fn negatively_scaled_members_that_egui_draws_are_reported_where_egui_draws_them() {
    let enclosing = Rect::from_min_max(pos2(80.0, 80.0), pos2(160.0, 160.0));
    let flip = TSTransform::new(vec2(300.0, 300.0), -1.0);
    let clip = Rect::from_min_max(pos2(150.0, 150.0), pos2(210.0, 210.0));
    // A member whose bounds enclose its clip mapped back through its negative scale, and a nested member whose inverted
    // clip the parent's negative scale turns into the whole plane.
    for (parent, parent_clip, member, member_clip) in
        [(TSTransform::IDENTITY, Rect::EVERYTHING, flip, clip), (flip, clip, TSTransform::IDENTITY, Rect::NOTHING)]
    {
        let chunk = move || {
            let inner =
                ClippedShape { clip_rect: member_clip, shape: Shape::rect_filled(enclosing, 0.0, FILL), transform_after_tessellation: member };
            let outer = ClippedShape { clip_rect: parent_clip, shape: Shape::PaintChunk(Arc::from([inner])), transform_after_tessellation: parent };
            Shape::PaintChunk(Arc::from([outer]))
        };
        let window = Rect::from_min_max(pos2(0.0, 0.0), pos2(400.0, 300.0));
        let expected = tessellated(ClippedShape { clip_rect: window, shape: chunk(), transform_after_tessellation: TSTransform::IDENTITY });
        assert_eq!(expected, vec![clip], "egui draws the member inside the clip");
        let paint = move |ui: &mut Ui| {
            ui.painter().add(chunk());
        };
        let mut fixture = Fixture::new(paint);
        fixture.settle();

        assert!(fixture.shape_bounds().contains(&clip), "{:?}", fixture.shape_bounds());
        for shapes in [fixture.frame_shapes(), Frames::new().frame_shapes(paint)] {
            let boxes: Vec<Rect> =
                shapes.iter().filter(|shape| matches!(shape, Shape::Rect(rect) if rect.fill == FILL)).map(Shape::visual_bounding_rect).collect();
            assert_eq!(boxes.len(), 1, "the member is painted: {boxes:?}");
            assert_eq!(boxes[0].intersect(clip), clip);
        }
        let boxes: Vec<_> = fixture
            .frame_clipped_shapes()
            .into_iter()
            .filter(|(_, shape)| matches!(shape, Shape::Rect(rect) if rect.fill == FILL))
            .map(|(clip, shape)| (clip, shape.visual_bounding_rect().intersect(clip)))
            .collect();
        assert_eq!(boxes, vec![(clip, clip)]);
    }
}

#[trial]
fn chunk_members_with_invalid_transforms_are_not_reported() {
    for scale in [0.0, -0.0, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        let transform = TSTransform::new(vec2(100.0, 100.0), scale);
        let mut fixture =
            Fixture::new(move |ui| {
                let galley = ui.painter().layout_no_wrap("shared".to_owned(), FontId::proportional(14.0), Color32::WHITE);
                let members = [Shape::rect_filled(BOX, 0.0, FILL), Shape::galley(TEXT_AT, galley.clone(), Color32::WHITE)]
                    .map(|shape| ClippedShape { clip_rect: MEMBER_CLIP, shape, transform_after_tessellation: transform });
                ui.painter().add(Shape::PaintChunk(Arc::from(members)));
                ui.painter().galley(TEXT_AT, galley, Color32::WHITE);
            });
        fixture.settle();

        let texts: Vec<_> = fixture.texts().iter().filter(|text| text.text == "shared").collect();
        assert_eq!(texts.len(), 1, "only the later valid run is reported for scale {scale}");
        assert_eq!(texts[0].rect.min, TEXT_AT);
        let hidden = Rect::from_min_max(pos2(100.0, 100.0), pos2(100.0, 100.0));
        assert!(!fixture.shape_bounds().contains(&hidden));
        for shapes in [fixture.frame_shapes(), fixture.frame_clipped_shapes().into_iter().map(|(_, shape)| shape).collect()] {
            assert!(!shapes.iter().any(|shape| matches!(shape, Shape::Rect(rect) if rect.fill == FILL)));
            let texts: Vec<_> = shapes.iter().filter_map(|shape| if let Shape::Text(text) = shape { Some(text) } else { None }).collect();
            assert_eq!(texts.len(), 1);
            assert_eq!(texts[0].pos, TEXT_AT);
        }
    }
}

#[trial]
fn identity_chunk_members_outside_their_clip_are_not_reported() {
    let clip = Rect::from_min_max(pos2(200.0, 100.0), pos2(300.0, 200.0));
    for nested in [false, true] {
        for coarse_culling in [false, true] {
            let paint = move |ui: &mut Ui| {
                ui.ctx().tessellation_options_mut(|options| options.coarse_tessellation_culling = coarse_culling);
                let galley = ui.painter().layout_no_wrap("hidden identity".to_owned(), FontId::proportional(14.0), Color32::WHITE);
                let parent = if nested { TSTransform::new(vec2(40.0, 20.0), 2.0) } else { TSTransform::IDENTITY };
                let members = [Shape::rect_filled(BOX, 0.0, FILL), Shape::galley(TEXT_AT, galley, Color32::WHITE)].map(|shape| ClippedShape {
                    clip_rect: parent.inverse() * clip,
                    shape: Shape::Vec(vec![shape]),
                    transform_after_tessellation: parent.inverse(),
                });
                let chunk = Shape::PaintChunk(Arc::from(members));
                let chunk = if nested {
                    Shape::PaintChunk(Arc::from([ClippedShape { clip_rect: clip, shape: chunk, transform_after_tessellation: parent }]))
                } else {
                    chunk
                };
                let expected = tessellated_with_options(ClippedShape::new(clip, chunk.clone()), ui.ctx().tessellation_options(|options| *options));
                assert!(expected.iter().all(|bounds| !bounds.is_positive()));
                ui.painter().add(chunk);
            };
            let mut fixture = Fixture::new(paint);
            fixture.settle();
            assert!(!fixture.texts().iter().any(|text| text.text == "hidden identity"));
            assert!(!fixture.shape_bounds().contains(&BOX));
            for shapes in [
                fixture.frame_shapes(),
                fixture.frame_clipped_shapes().into_iter().map(|(_, shape)| shape).collect(),
                Frames::new().frame_shapes(paint),
            ] {
                assert!(!shapes.iter().any(|shape| matches!(shape, Shape::Rect(rect) if rect.fill == FILL)));
                assert!(!shapes.iter().any(|shape| matches!(shape, Shape::Text(text) if text.galley.job.text == "hidden identity")));
            }
        }
    }
}

#[trial]
fn positively_transformed_culled_ellipses_are_excluded_from_bounds() {
    let transform = TSTransform::new(vec2(20.0, 10.0), 1.5);
    let source_clip = Rect::from_min_max(pos2(115.0, 170.0), pos2(125.0, 180.0));
    let clip = transform * source_clip;
    let ellipse = egui::epaint::EllipseShape {
        center: pos2(120.0, 120.0),
        radius: vec2(80.0, 10.0),
        fill: FILL,
        stroke: egui::Stroke::NONE,
        angle: std::f32::consts::FRAC_PI_2,
    };
    let bounds = (transform * ellipse.visual_bounding_rect()).intersect(clip);
    assert!(bounds.is_positive());
    let member = ClippedShape { clip_rect: clip, shape: Shape::Ellipse(ellipse), transform_after_tessellation: transform };
    assert!(tessellated(member.clone()).is_empty());
    for in_chunk in [false, true] {
        let member = member.clone();
        let paint = move |ui: &mut Ui| {
            if in_chunk {
                ui.painter().add(Shape::PaintChunk(Arc::from([member.clone()])));
            } else {
                let layer = egui::LayerId::new(egui::Order::Foreground, egui::Id::unique("culled ellipse"));
                let painter = egui::Painter::new(ui.ctx().clone(), layer, source_clip);
                painter.add(member.shape.clone());
                ui.ctx().transform_layer_shapes_after_rounding(layer, transform);
            }
        };
        let mut fixture = Fixture::new(paint.clone());
        fixture.settle();
        assert!(!fixture.shape_bounds().contains(&bounds));
        for shapes in
            [fixture.frame_shapes(), fixture.frame_clipped_shapes().into_iter().map(|(_, shape)| shape).collect(), Frames::new().frame_shapes(paint)]
        {
            assert!(!shapes.iter().any(|shape| matches!(shape, Shape::Ellipse(ellipse) if ellipse.fill == FILL)));
        }
    }
}

#[trial]
fn mirrored_textured_rectangles_preserve_tessellated_positions_and_uvs() {
    let transform = TSTransform::new(vec2(300.0, 300.0), -1.0);
    let clip = Rect::from_min_max(pos2(100.0, 100.0), pos2(260.0, 260.0));
    let uv = Rect::from_min_max(pos2(0.125, 0.25), pos2(0.75, 0.875));
    let source = egui::epaint::RectShape::filled(Rect::from_min_max(pos2(80.0, 80.0), pos2(160.0, 160.0)), 0.0, Color32::WHITE)
        .with_texture(egui::TextureId::User(7), uv);
    let member = ClippedShape { clip_rect: clip, shape: Shape::Rect(source), transform_after_tessellation: transform };
    let options = egui::epaint::TessellationOptions { coarse_tessellation_culling: false, feathering: false, ..Default::default() };
    let vertices = |shape| {
        egui::epaint::Tessellator::new(1.0, options, [1, 1], Vec::new())
            .tessellate_shapes(vec![shape])
            .into_iter()
            .flat_map(|primitive| match primitive.primitive {
                egui::epaint::Primitive::Mesh(mesh) => mesh.vertices.into_iter().map(|vertex| (vertex.pos, vertex.uv)).collect::<Vec<_>>(),
                egui::epaint::Primitive::Callback(_) => Vec::new(),
            })
            .collect::<Vec<_>>()
    };
    let expected = vertices(member.clone());
    assert!(!expected.is_empty());
    let paint = move |ui: &mut Ui| {
        ui.ctx().tessellation_options_mut(|current| *current = options);
        ui.painter().add(Shape::PaintChunk(Arc::from([member.clone()])));
    };
    let mut fixture = Fixture::new(paint.clone());
    fixture.settle();
    for shapes in
        [fixture.frame_shapes(), fixture.frame_clipped_shapes().into_iter().map(|(_, shape)| shape).collect(), Frames::new().frame_shapes(paint)]
    {
        let rects: Vec<_> = shapes.iter().filter_map(|shape| if let Shape::Rect(rect) = shape { Some(rect) } else { None }).collect();
        assert_eq!(rects.len(), 1);
        let actual = vertices(ClippedShape::new(clip, Shape::Rect(rects[0].clone())));
        assert_eq!(actual.len(), expected.len());
        for vertex in &expected {
            assert!(actual.contains(vertex), "the mirrored rectangle preserves position and UV {vertex:?}");
        }
    }
}

#[trial]
fn mirrored_text_rows_have_ordered_rects_and_unchanged_tessellation() {
    let transform = TSTransform::new(vec2(300.0, 300.0), -2.0);
    let clip = Rect::from_min_max(pos2(0.0, 0.0), pos2(400.0, 300.0));
    let options = egui::epaint::TessellationOptions { coarse_tessellation_culling: false, round_text_to_pixels: false, ..Default::default() };
    let paint = move |ui: &mut Ui| {
        ui.ctx().tessellation_options_mut(|current| *current = options);
        let galley = ui.painter().layout_no_wrap("first\n\nsecond\n".to_owned(), FontId::proportional(14.0), Color32::WHITE);
        let members = [TSTransform::IDENTITY, transform].map(|transform| ClippedShape {
            clip_rect: clip,
            shape: Shape::galley(TEXT_AT, galley.clone(), Color32::WHITE),
            transform_after_tessellation: transform,
        });
        ui.painter().add(Shape::PaintChunk(Arc::from(members)));
    };
    let mut fixture = Fixture::new(paint);
    fixture.settle();
    for shapes in
        [fixture.frame_shapes(), fixture.frame_clipped_shapes().into_iter().map(|(_, shape)| shape).collect(), Frames::new().frame_shapes(paint)]
    {
        let texts: Vec<_> = shapes.iter().filter_map(|shape| if let Shape::Text(text) = shape { Some(text) } else { None }).collect();
        assert_eq!(texts.len(), 2);
        let (original, mirrored) = (texts[0], texts[1]);
        assert_eq!(mirrored.galley.rows.len(), original.galley.rows.len());
        for (row, source) in mirrored.galley.rows.iter().zip(&original.galley.rows) {
            let expected = transform.scaling * source.rect();
            assert_eq!(row.rect(), Rect::from_two_pos(expected.min, expected.max));
            assert!(row.rect().min.x <= row.rect().max.x && row.rect().min.y <= row.rect().max.y);
            assert_eq!(row.glyphs.len(), source.glyphs.len());
            assert_eq!(row.visuals.mesh.vertices.len(), source.visuals.mesh.vertices.len());
            for (glyph, source_glyph) in row.glyphs.iter().zip(&source.glyphs) {
                let expected = transform.scaling * source_glyph.logical_rect().translate(source.pos.to_vec2());
                let actual = glyph.logical_rect().translate(row.pos.to_vec2());
                assert!(actual.min.distance(expected.max) < 0.001);
                assert!(actual.max.distance(expected.min) < 0.001);
            }
            for (vertex, source_vertex) in row.visuals.mesh.vertices.iter().zip(&source.visuals.mesh.vertices) {
                let expected = (source.pos + source_vertex.pos.to_vec2()) * transform.scaling;
                assert!((row.pos + vertex.pos.to_vec2()).distance(expected) < 0.001);
                assert_eq!(vertex.uv, source_vertex.uv);
            }
        }
        let expected = tessellated_with_options(
            ClippedShape { clip_rect: clip, shape: Shape::Text(original.clone()), transform_after_tessellation: transform },
            options,
        );
        assert!(!expected.is_empty());
        assert_eq!(tessellated_with_options(ClippedShape::new(clip, Shape::Text(mirrored.clone())), options), expected);
    }
}

#[trial]
fn transformed_text_shapes_and_bounds_snap_the_source_origin() {
    let origin = pos2(10.4, 30.4);
    let transform = TSTransform::new(vec2(0.3, 0.3), 1.5);
    let pixels_per_point = 1.0;
    let snapped = egui::emath::GuiRounding::round_to_pixels(origin, pixels_per_point);
    let expected_bounds = Rc::new(Cell::new(Rect::NOTHING));
    let recorded = expected_bounds.clone();
    let paint = move |ui: &mut Ui| {
        ui.ctx().tessellation_options_mut(|options| options.round_text_to_pixels = true);
        let galley = ui.painter().layout_no_wrap("source snapping".to_owned(), FontId::proportional(14.0), Color32::WHITE);
        let text = egui::epaint::TextShape::new(snapped, galley.clone(), Color32::WHITE);
        recorded.set(transform * text.visual_bounding_rect());
        let members = [TSTransform::IDENTITY, transform].map(|transform| ClippedShape {
            clip_rect: Rect::EVERYTHING,
            shape: Shape::galley(origin, galley.clone(), Color32::WHITE),
            transform_after_tessellation: transform,
        });
        ui.painter().add(Shape::PaintChunk(Arc::from(members)));
    };
    let mut fixture = Fixture::new(paint.clone());
    fixture.pixels_per_point(pixels_per_point);
    fixture.settle();
    assert!(fixture.shape_bounds().contains(&expected_bounds.get()), "{:?}", fixture.shape_bounds());

    for shapes in
        [fixture.frame_shapes(), fixture.frame_clipped_shapes().into_iter().map(|(_, shape)| shape).collect(), Frames::new().frame_shapes(paint)]
    {
        let texts: Vec<_> = shapes.iter().filter_map(|shape| if let Shape::Text(text) = shape { Some(text) } else { None }).collect();
        assert_eq!(texts.len(), 2);
        assert_eq!(texts[0].pos, origin);
        assert_eq!(texts[1].pos, transform * snapped);
    }
}

#[trial]
fn mirrored_glyph_logical_rects_are_ordered_and_cover_the_transformed_source() {
    for scale in [-1.0, -1.5, -2.0] {
        let transform = TSTransform::new(vec2(300.0, 250.0), scale);
        let paint = move |ui: &mut Ui| {
            ui.ctx().tessellation_options_mut(|options| {
                options.coarse_tessellation_culling = false;
                options.round_text_to_pixels = false;
            });
            let galley = ui.painter().layout_no_wrap("first\nsecond".to_owned(), FontId::proportional(14.0), Color32::WHITE);
            let members = [TSTransform::IDENTITY, transform].map(|transform| ClippedShape {
                clip_rect: Rect::EVERYTHING,
                shape: Shape::galley(TEXT_AT, galley.clone(), Color32::WHITE),
                transform_after_tessellation: transform,
            });
            ui.painter().add(Shape::PaintChunk(Arc::from(members)));
        };
        let mut fixture = Fixture::new(paint);
        fixture.settle();
        for shapes in
            [fixture.frame_shapes(), fixture.frame_clipped_shapes().into_iter().map(|(_, shape)| shape).collect(), Frames::new().frame_shapes(paint)]
        {
            let texts: Vec<_> = shapes.iter().filter_map(|shape| if let Shape::Text(text) = shape { Some(text) } else { None }).collect();
            assert_eq!(texts.len(), 2);
            let (original, mirrored) = (texts[0], texts[1]);
            assert_eq!(mirrored.galley.rows.len(), original.galley.rows.len());
            assert!(mirrored.galley.rect.min.x <= mirrored.galley.rect.max.x && mirrored.galley.rect.min.y <= mirrored.galley.rect.max.y);
            for (row, source) in mirrored.galley.rows.iter().zip(&original.galley.rows) {
                assert!(!row.glyphs.is_empty());
                assert_eq!(row.glyphs.len(), source.glyphs.len());
                for (glyph, source_glyph) in row.glyphs.iter().zip(&source.glyphs) {
                    assert!(glyph.advance_width >= 0.0 && glyph.line_height >= 0.0 && glyph.font_ascent >= 0.0);
                    assert!(glyph.font_height >= 0.0 && glyph.font_face_ascent >= 0.0 && glyph.font_face_height >= 0.0);
                    let rect = glyph.logical_rect();
                    assert!(rect.min.x <= rect.max.x && rect.min.y <= rect.max.y);
                    let actual = rect.translate(mirrored.pos.to_vec2() + row.pos.to_vec2());
                    let expected = transform * source_glyph.logical_rect().translate(original.pos.to_vec2() + source.pos.to_vec2());
                    assert!(actual.min.distance(expected.max) < 0.001, "{actual:?} versus {expected:?}");
                    assert!(actual.max.distance(expected.min) < 0.001, "{actual:?} versus {expected:?}");
                    assert!(glyph.uv_rect.size.x >= 0.0 && glyph.uv_rect.size.y >= 0.0, "{:?}", glyph.uv_rect);
                    assert_eq!((glyph.uv_rect.min, glyph.uv_rect.max), (source_glyph.uv_rect.min, source_glyph.uv_rect.max));
                    let uv_at = |glyph: &egui::epaint::text::Glyph, at: egui::Pos2| {
                        Rect::from_min_size(at + glyph.pos.to_vec2() + glyph.uv_rect.offset, glyph.uv_rect.size)
                    };
                    let actual = uv_at(glyph, mirrored.pos + row.pos.to_vec2());
                    let source_uv = uv_at(source_glyph, original.pos + source.pos.to_vec2());
                    let expected = Rect::from_two_pos(transform * source_uv.min, transform * source_uv.max);
                    assert!(actual.min.distance(expected.min) < 0.001 && actual.max.distance(expected.max) < 0.001, "{actual:?} versus {expected:?}");
                }
                assert!(row.size.x >= 0.0 && row.size.y >= 0.0, "{:?}", row.size);
                assert!(!row.visuals.mesh.vertices.is_empty());
                assert_eq!(row.visuals.mesh.vertices.len(), source.visuals.mesh.vertices.len());
                for (vertex, source_vertex) in row.visuals.mesh.vertices.iter().zip(&source.visuals.mesh.vertices) {
                    let actual = mirrored.pos + row.pos.to_vec2() + vertex.pos.to_vec2();
                    let expected = transform * (original.pos + source.pos.to_vec2() + source_vertex.pos.to_vec2());
                    assert!(actual.distance(expected) < 0.001);
                    assert_eq!(vertex.uv, source_vertex.uv);
                }
            }
        }
    }
}

#[trial]
fn painted_text_origins_are_snapped_before_the_paint_transform() {
    let origin = pos2(10.2, 30.2);
    let pixels_per_point = 1.5;
    for round_text_to_pixels in [false, true] {
        for scale in [1.0, 2.0, -2.0] {
            let transform = TSTransform::new(vec2(200.25, 150.25), scale);
            let expected = Rc::new(Cell::new((Rect::NOTHING, 0.0)));
            let recorded = expected.clone();
            let mut fixture = Fixture::new(move |ui| {
                let options = egui::epaint::TessellationOptions { coarse_tessellation_culling: false, round_text_to_pixels, ..Default::default() };
                ui.ctx().tessellation_options_mut(|current| *current = options);
                let galley = ui.painter().layout_no_wrap("snapped origin".to_owned(), FontId::proportional(14.0), Color32::WHITE);
                let pos = if round_text_to_pixels { egui::emath::GuiRounding::round_to_pixels(origin, pixels_per_point) } else { origin };
                let moved = transform * galley.rect.translate(pos.to_vec2());
                let row = &galley.rows[0];
                let baseline = transform * pos2(0.0, pos.y + (row.pos.y + row.glyphs[0].pos.y));
                recorded.set((Rect::from_two_pos(moved.min, moved.max), baseline.y));
                let shape = Shape::galley(origin, galley.clone(), Color32::WHITE);
                let member = ClippedShape { clip_rect: Rect::EVERYTHING, shape, transform_after_tessellation: transform };
                let snapped = ClippedShape {
                    clip_rect: Rect::EVERYTHING,
                    shape: Shape::galley(pos, galley, Color32::WHITE),
                    transform_after_tessellation: transform,
                };
                let vertices = |shape, options| {
                    egui::epaint::Tessellator::new(pixels_per_point, options, [1, 1], Vec::new())
                        .tessellate_shapes(vec![shape])
                        .into_iter()
                        .flat_map(|primitive| match primitive.primitive {
                            egui::epaint::Primitive::Mesh(mesh) => mesh.vertices.into_iter().map(|vertex| vertex.pos).collect::<Vec<_>>(),
                            egui::epaint::Primitive::Callback(_) => Vec::new(),
                        })
                        .collect::<Vec<_>>()
                };
                let actual = vertices(member.clone(), options);
                assert!(!actual.is_empty());
                assert_eq!(actual, vertices(snapped, egui::epaint::TessellationOptions { round_text_to_pixels: false, ..options }));
                ui.painter().add(Shape::PaintChunk(Arc::from([member])));
            });
            fixture.pixels_per_point(pixels_per_point);
            fixture.settle();
            let text = fixture.texts().iter().find(|text| text.text == "snapped origin").expect("the text is painted");
            let (rect, baseline) = expected.get();
            assert_eq!(text.rect, rect, "rounding {round_text_to_pixels}, scale {scale}");
            assert_eq!(text.baseline, baseline, "rounding {round_text_to_pixels}, scale {scale}");
        }
    }
}

#[trial]
fn mirrored_text_underlines_match_egui_vertices() {
    let clip = Rect::from_min_max(pos2(0.0, 0.0), pos2(400.0, 300.0));
    for scale in [-1.0, -2.0] {
        for angle in [0.0, 0.35] {
            let transform = TSTransform::new(vec2(300.0, 250.0), scale);
            let options = egui::epaint::TessellationOptions {
                coarse_tessellation_culling: false,
                feathering: true,
                round_line_segments_to_pixels: scale == -1.0,
                ..Default::default()
            };
            let underline_vertices = |shapes| {
                egui::epaint::Tessellator::new(1.0, options, [1, 1], Vec::new())
                    .tessellate_shapes(shapes)
                    .into_iter()
                    .flat_map(|primitive| match primitive.primitive {
                        egui::epaint::Primitive::Mesh(mesh) => {
                            mesh.vertices.into_iter().filter(|vertex| vertex.color == FILL).map(|vertex| vertex.pos).collect::<Vec<_>>()
                        }
                        egui::epaint::Primitive::Callback(_) => Vec::new(),
                    })
                    .collect::<Vec<_>>()
            };
            let source = Rc::new(std::cell::RefCell::new(Vec::new()));
            let recorded = source.clone();
            let paint = move |ui: &mut Ui| {
                ui.ctx().tessellation_options_mut(|current| *current = options);
                let galley = ui.painter().layout_no_wrap("first\n\nsecond".to_owned(), FontId::proportional(14.0), Color32::WHITE);
                let mut text = egui::epaint::TextShape::new(TEXT_AT, galley, Color32::WHITE).with_underline(egui::Stroke::new(2.0, FILL));
                text.angle = angle;
                let member = ClippedShape { clip_rect: clip, shape: Shape::Text(text), transform_after_tessellation: transform };
                *recorded.borrow_mut() = vec![member.clone()];
                ui.painter().add(Shape::PaintChunk(Arc::from([member])));
            };
            let mut fixture = Fixture::new(paint.clone());
            fixture.settle();
            let expected = underline_vertices(source.borrow().clone());
            assert!(!expected.is_empty());
            let clipped = fixture.frame_clipped_shapes();
            let text_index = clipped.iter().position(|(_, shape)| matches!(shape, Shape::Text(_))).expect("the text is returned");
            assert!(matches!(&clipped[text_index].1, Shape::Text(text) if text.underline == egui::Stroke::NONE));
            for (line_clip, line) in &clipped[text_index + 1..text_index + 3] {
                assert_eq!(*line_clip, clipped[text_index].0);
                assert!(matches!(line, Shape::Mesh(mesh) if mesh.vertices.iter().any(|vertex| vertex.color == FILL)));
            }
            for shapes in [
                fixture.frame_shapes().into_iter().map(|shape| ClippedShape::new(clip, shape)).collect(),
                clipped.into_iter().map(|(clip, shape)| ClippedShape::new(clip, shape)).collect(),
                Frames::new().frame_shapes(paint).into_iter().map(|shape| ClippedShape::new(clip, shape)).collect(),
            ] {
                let actual = underline_vertices(shapes);
                assert_eq!(actual.len(), expected.len());
                for vertex in &expected {
                    assert!(actual.iter().any(|actual| actual.distance(*vertex) < 0.001), "missing underline vertex {vertex:?}");
                }
            }
        }
    }
}

#[trial]
fn scaled_chunk_text_glyphs_match_reported_baselines() {
    let mut fixture = Fixture::new(|ui| {
        let galley = ui.painter().layout_no_wrap("first\nsecond".to_owned(), FontId::proportional(14.0), Color32::WHITE);
        let members = [TSTransform::IDENTITY, composed()].map(|transform| ClippedShape {
            clip_rect: Rect::EVERYTHING,
            shape: Shape::galley(TEXT_AT, galley.clone(), Color32::WHITE),
            transform_after_tessellation: transform,
        });
        ui.painter().add(Shape::PaintChunk(Arc::from(members)));
    });
    fixture.settle();

    for shapes in [fixture.frame_shapes(), fixture.frame_clipped_shapes().into_iter().map(|(_, shape)| shape).collect()] {
        let texts: Vec<_> = shapes.iter().filter_map(|shape| if let Shape::Text(text) = shape { Some(text) } else { None }).collect();
        assert_eq!(texts.len(), 2);
        let (original, scaled) = (texts[0], texts[1]);
        let scale = composed().scaling;
        assert_eq!(scaled.pos, composed() * original.pos);
        assert_eq!(scaled.galley.rows.len(), original.galley.rows.len());
        for (row, source) in scaled.galley.rows.iter().zip(&original.galley.rows) {
            assert_eq!(row.row.glyphs.len(), source.row.glyphs.len());
            assert!(!row.row.glyphs.is_empty());
            for (glyph, source) in row.row.glyphs.iter().zip(&source.row.glyphs) {
                assert_eq!(glyph.pos, source.pos * scale);
                assert_eq!(glyph.advance_width, source.advance_width * scale);
                assert_eq!(glyph.line_height, source.line_height * scale);
                assert_eq!(glyph.font_ascent, source.font_ascent * scale);
                assert_eq!(glyph.font_height, source.font_height * scale);
                assert_eq!(glyph.font_face_ascent, source.font_face_ascent * scale);
                assert_eq!(glyph.font_face_height, source.font_face_height * scale);
                assert_eq!(glyph.uv_rect.offset, source.uv_rect.offset * scale);
                assert_eq!(glyph.uv_rect.size, source.uv_rect.size * scale);
                assert_eq!(glyph.uv_rect.min, source.uv_rect.min);
                assert_eq!(glyph.uv_rect.max, source.uv_rect.max);
            }
        }
        let first = &scaled.galley.rows[0];
        let baseline = scaled.pos.y + first.pos.y + first.row.glyphs[0].pos.y;
        let reported = fixture.texts().iter().find(|text| text.rect.min == scaled.pos).expect("the scaled text is reported");
        assert!((baseline - reported.baseline).abs() < 0.001);
    }
}
