//! The test fixtures read a paint chunk's members where egui draws them: each member moves by its own transform after
//! the chunk's and shows only inside its own clip rect within the chunk's.

use craft_ui::testing::{Fixture, Frames, trial};
use egui::emath::TSTransform;
use egui::epaint::ClippedShape;
use egui::{Color32, FontId, Rect, Shape, Ui, Vec2, pos2, vec2};
use std::cell::Cell;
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
