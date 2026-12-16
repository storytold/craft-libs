//! A group's thumbnail tile (photocraft#8451): its folder glyph stands on the row with no box around it, so a group
//! reads apart from the layers inside it, while a layer with no picture keeps its sunken placeholder and a group keeps
//! its mask thumbnails.

use craft_layers::testing;
use craft_layers::ui::mock::FakeLayers;
use craft_layers::ui::options::LayersSettings;
use craft_layers::ui::panel::LayersPanel;
use craft_layers::ui::thumbs::LayerThumb;
use craft_layers::ui::tree::{LayerInfo, LayerKind, LayerPart, LayerSelection, MaskInfo};
use craft_ui::contract::Tracked;
use craft_ui::list::ThumbSize;
use craft_ui::primitives::textures::{FakeThumbSource, ThumbnailOptions, Thumbnails};
use craft_ui::testing::{Fixture, trial};
use egui::{Color32, Rect, Shape, TextureId, Vec2};

/// The panel's room: wide enough for a row's parts and inside the 800 by 600 screen of a fixture.
const PANEL: Vec2 = Vec2::new(420.0, 560.0);
/// How far past a cell's edge a box drawn for the cell may reach.
const EDGE: f32 = 1.0;
/// The least share of a cell a fill must cover to be a box behind the whole cell, not a mark on it.
const BOX_SHARE: f32 = 0.9;
/// How far outside a cell the frame of its slot may stand.
const FRAME_REACH: f32 = 4.0;

/// A group with a layer mask and an adjustment layer, at the large thumbnail size, with no pictures, the group selected
/// when `selected`: the fixture and the two layers.
fn rig(selected: bool) -> (Fixture, LayerInfo, LayerInfo) {
    let mut group = LayerInfo::new("Folder B", LayerKind::Group);
    group.masks.push(MaskInfo::new(LayerPart::LayerMask, true, true));
    let adjustment = LayerInfo::new("Curves 1", LayerKind::Adjustment);
    let mut tree = FakeLayers::default();
    let folder = tree.add(None, group.clone(), false);
    tree.add(None, adjustment.clone(), false);
    if selected {
        tree.selection = LayerSelection::new(vec![folder], Some(folder), LayerPart::Pixels);
    }
    let tree = Tracked::new(tree);
    let mut settings = LayersSettings::default();
    settings.options.thumbnail_size = ThumbSize::Large;
    let mut fixture = Fixture::new(move |ui| {
        let _ = LayersPanel::new(&tree).settings(&settings).show(ui);
    });
    fixture.room(PANEL);
    fixture.settle();
    (fixture, group, adjustment)
}

/// The rect of the cell of the row named after `info` that shows `part`.
fn cell(fixture: &Fixture, info: &LayerInfo, part: LayerPart) -> Option<Rect> {
    let row = fixture.by_label(&info.name).unwrap_or_else(|| panic!("no row {}", info.name)).node.into();
    testing::thumb_rect(fixture.ctx(), row, info, part)
}

/// What the last frame painted at a cell.
#[derive(Default)]
struct Painted {
    /// A fill covers the whole cell (a box behind it).
    boxed: bool,
    /// A glyph (a textured mesh) sits on it, in this colour.
    glyph: Option<Color32>,
    /// A stroked rect runs round the cell (a frame).
    framed: bool,
}

/// What the last frame painted at `cell`.
fn inside(shapes: &[Shape], cell: Rect) -> Painted {
    fn walk(shape: &Shape, cell: Rect, found: &mut Painted) {
        let room = cell.expand(EDGE);
        match shape {
            Shape::Vec(shapes) => shapes.iter().for_each(|shape| walk(shape, cell, found)),
            Shape::Mesh(mesh) if mesh.texture_id != TextureId::default() => {
                if room.contains_rect(mesh.calc_bounds()) {
                    found.glyph = mesh.vertices.first().map(|v| v.color);
                }
            }
            Shape::Rect(rect) => {
                found.boxed |= rect.fill.a() > 0 && room.contains_rect(rect.rect) && rect.rect.area() >= cell.area() * BOX_SHARE;
                found.framed |=
                    !rect.stroke.is_empty() && rect.rect.expand(EDGE).contains_rect(cell) && cell.expand(FRAME_REACH).contains_rect(rect.rect);
            }
            Shape::Mesh(mesh) => {
                let bounds = mesh.calc_bounds();
                found.boxed |=
                    mesh.vertices.iter().any(|v| v.color.a() > 0) && room.contains_rect(bounds) && bounds.area() >= cell.area() * BOX_SHARE;
            }
            _ => {}
        }
    }
    let mut found = Painted::default();
    shapes.iter().for_each(|shape| walk(shape, cell, &mut found));
    found
}

/// A group with no picture shows its folder glyph with no box behind it and no frame round it; a layer with no picture
/// keeps its box and its frame.
#[trial]
fn a_groups_folder_glyph_has_no_box_and_a_layers_placeholder_keeps_one() {
    let (mut fixture, group, adjustment) = rig(false);
    let folder = cell(&fixture, &group, LayerPart::Pixels).unwrap_or_else(|| panic!("no group tile"));
    let curves = cell(&fixture, &adjustment, LayerPart::Pixels).unwrap_or_else(|| panic!("no adjustment tile"));
    let shapes = fixture.frame_shapes();

    let painted = inside(&shapes, folder);
    assert!(painted.glyph.is_some(), "the group's tile {folder:?} shows its folder glyph");
    assert!(!painted.boxed, "nothing fills the group's tile {folder:?} behind its glyph");
    assert!(!painted.framed, "no frame runs round the group's tile {folder:?}");

    let painted = inside(&shapes, curves);
    assert!(painted.glyph.is_some() && painted.boxed, "the adjustment layer's tile {curves:?} keeps its glyph on a box");
    assert!(painted.framed, "the adjustment layer's tile {curves:?} keeps its frame");
}

/// A group that the app gives a picture keeps the frame every picture has, on its slot edge as an adjustment layer's
/// picture does: only the folder glyph stands without one.
#[trial]
fn a_group_with_a_picture_keeps_its_frame() {
    let mut group = LayerInfo::new("Folder B", LayerKind::Group);
    group.masks.push(MaskInfo::new(LayerPart::LayerMask, true, true));
    let adjustment = LayerInfo::new("Curves 1", LayerKind::Adjustment);
    let mut tree = FakeLayers::default();
    tree.add(None, group.clone(), false);
    tree.add(None, adjustment.clone(), false);
    let tree = Tracked::new(tree);
    let mut settings = LayersSettings::default();
    settings.options.thumbnail_size = ThumbSize::Large;
    let source = FakeThumbSource::new().opaque(true);
    let mut fixture = Fixture::new(move |ui| {
        let options = ThumbnailOptions::default();
        let thumbs = Thumbnails::<LayerThumb<u32>>::in_context(ui.ctx(), "group-picture", options);
        let _ = LayersPanel::new(&tree).settings(&settings).thumbnails(&thumbs, &source).show(ui);
    });
    fixture.room(PANEL);
    fixture.settle();
    let folder = cell(&fixture, &group, LayerPart::Pixels).unwrap_or_else(|| panic!("no group tile"));
    let curves = cell(&fixture, &adjustment, LayerPart::Pixels).unwrap_or_else(|| panic!("no adjustment tile"));
    // What counts as shown: a rect that the clip it is painted under does not wholly contain is dropped, even though
    // a stroke partly inside its clip would still show in part. Stricter than the screen, so a frame only counts when
    // it lies inside its clip.
    let shapes: Vec<Shape> = fixture
        .frame_clipped_shapes()
        .into_iter()
        .filter(|(clip, shape)| !matches!(shape, Shape::Rect(rect) if !clip.expand(0.01).contains_rect(rect.rect)))
        .map(|(_, shape)| shape)
        .collect();

    let painted = inside(&shapes, curves);
    assert!(painted.glyph.is_some() && painted.framed, "the adjustment layer's picture {curves:?} has its frame");
    let painted = inside(&shapes, folder);
    assert!(painted.glyph.is_some(), "the group's tile {folder:?} shows its picture");
    assert!(painted.framed, "the group's picture {folder:?} has its frame");
}

/// A selected group's folder glyph is inked as the selected row's own ink, not as it is on a plain row, so it reads on
/// the selection's fill.
#[trial]
fn a_selected_groups_folder_glyph_follows_the_rows_ink() {
    let glyph = |selected: bool| {
        let (mut fixture, group, _) = rig(selected);
        let folder = cell(&fixture, &group, LayerPart::Pixels).unwrap_or_else(|| panic!("no group tile"));
        let shapes = fixture.frame_shapes();
        inside(&shapes, folder).glyph.unwrap_or_else(|| panic!("no folder glyph in {folder:?}"))
    };
    assert_ne!(glyph(true), glyph(false), "the glyph of a selected group takes the selected row's ink");
}

/// The group keeps its tile and its mask thumbnail beside it, so the mask's target and clicks still have a place.
#[trial]
fn a_group_keeps_its_tile_and_its_mask_thumbnail() {
    let (fixture, group, _) = rig(false);
    let folder = cell(&fixture, &group, LayerPart::Pixels).unwrap_or_else(|| panic!("no group tile"));
    let mask = cell(&fixture, &group, LayerPart::LayerMask).unwrap_or_else(|| panic!("no mask thumbnail"));
    assert!(mask.min.x >= folder.max.x, "the mask thumbnail {mask:?} follows the group's tile {folder:?}");
}
