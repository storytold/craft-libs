//! A frame row's two cells (photocraft#20356): the shape cell carries the frame badge in its corner, an empty frame's
//! content cell is a plain placeholder, and the frame as a whole is marked on its shape cell.

use craft_layers::testing;
use craft_layers::ui::mock::FakeLayers;
use craft_layers::ui::options::LayersSettings;
use craft_layers::ui::panel::LayersPanel;
use craft_layers::ui::tree::{LayerInfo, LayerKind, LayerPart, LayerSelection, MaskInfo};
use craft_ui::contract::Tracked;
use craft_ui::list::ThumbSize;
use craft_ui::testing::{Fixture, trial};
use egui::{Rect, Vec2};

/// The panel's room: wide enough for a row's parts and inside the 800 by 600 screen of a fixture.
const PANEL: Vec2 = Vec2::new(420.0, 560.0);
/// How far outside a cell the row marks the target.
const AROUND: f32 = 6.0;
/// How far past a cell's edge its own frame line may paint: a mark lies further out.
const FRAME_CLEAR: f32 = 1.0;

/// An empty, active frame with a layer mask after its content cell, at the large thumbnail size, with no pictures:
/// the fixture and the frame.
fn rig() -> (Fixture, LayerInfo) {
    let mut frame = LayerInfo::new("Frame 1", LayerKind::Frame);
    frame.masks.push(MaskInfo::new(LayerPart::LayerMask, true, true));
    let mut tree = FakeLayers::default();
    let id = tree.add(None, frame.clone(), false);
    tree.selection = LayerSelection::new(vec![id], Some(id), LayerPart::Pixels);
    let tree = Tracked::new(tree);
    let mut settings = LayersSettings::default();
    settings.options.thumbnail_size = ThumbSize::Large;
    let mut fixture = Fixture::new(move |ui| {
        let _ = LayersPanel::new(&tree).settings(&settings).show(ui);
    });
    fixture.room(PANEL);
    fixture.settle();
    (fixture, frame)
}

/// The rect of the frame row's cell that shows `part`.
fn cell(fixture: &Fixture, frame: &LayerInfo, part: LayerPart) -> Rect {
    let row = fixture.by_label("Frame 1").unwrap_or_else(|| panic!("no frame row")).node.into();
    testing::thumb_rect(fixture.ctx(), row, frame, part).unwrap_or_else(|| panic!("no {part:?} cell"))
}

/// The bounds of the shapes the last frame painted.
fn painted(fixture: &mut Fixture) -> Vec<Rect> {
    fixture.frame_shapes().iter().map(|shape| shape.visual_bounding_rect()).filter(|rect| rect.is_finite()).collect()
}

/// The shape cell carries a badge in its lower right corner; the content cell of an empty frame draws nothing on its
/// placeholder (no frame glyph of its own).
#[trial]
fn an_empty_frames_badge_is_on_its_shape_cell_and_its_content_cell_is_plain() {
    let (mut fixture, frame) = rig();
    let shape = cell(&fixture, &frame, LayerPart::FrameShape);
    let content = cell(&fixture, &frame, LayerPart::FrameContent);
    let shapes = painted(&mut fixture);

    let badged = shapes.iter().any(|rect| shape.contains_rect(*rect) && rect.min.x > shape.center().x && rect.min.y > shape.center().y);
    assert!(badged, "a badge sits in the lower right of the shape cell {shape:?}");

    let marks: Vec<&Rect> = shapes.iter().filter(|rect| content.contains_rect(**rect) && rect.area() < content.area() / 2.0).collect();
    assert!(marks.is_empty(), "nothing is drawn on the empty content cell {content:?}: {marks:?}");
}

/// The bounds of the target marks painted in `room`, a cell or several, that rise above `cell`'s top edge clear of the
/// cell's own frame (a thin line on the slot's edge): the ring all round a targeted thumbnail, or the brackets at its
/// corners.
fn marks(shapes: &[Rect], room: Rect, cell: Rect) -> Vec<Rect> {
    shapes.iter().copied().filter(|rect| room.expand(AROUND).contains_rect(*rect) && rect.min.y < cell.min.y - FRAME_CLEAR).collect()
}

/// A frame targeted as a whole is marked on its shape cell, and no mark reaches over its content cell.
#[trial]
fn a_whole_frame_target_is_marked_on_the_shape_cell_alone() {
    let (mut fixture, frame) = rig();
    let shape = cell(&fixture, &frame, LayerPart::FrameShape);
    let content = cell(&fixture, &frame, LayerPart::FrameContent);
    let shapes = painted(&mut fixture);
    assert!(!marks(&shapes, shape, shape).is_empty(), "the shape cell {shape:?} is marked");
    // A mark over both cells, or around the content cell, rises above the content cell and spans into it.
    let over: Vec<Rect> = marks(&shapes, shape.union(content), content).into_iter().filter(|rect| rect.max.x > content.min.x + FRAME_CLEAR).collect();
    assert!(over.is_empty(), "no mark reaches over the content cell {content:?}: {over:?}");
}
