//! `LayersPanel` lock indicator: Lock All shows a filled lock, a partial lock set an outlined one, and the row's
//! description says which (photocraft#20351).

use craft_layers::ui::mock::FakeLayers;
use craft_layers::ui::panel::LayersPanel;
use craft_layers::ui::tree::{LayerInfo, LayerKind};
use craft_ui::contract::Tracked;
use craft_ui::testing::{Fixture, trial};
use egui::{Rect, Shape, TextureId, Vec2};
use std::cell::RefCell;
use std::rc::Rc;

/// "All" with Lock All, "Pixels" with only Lock image pixels, and a Background with its transparency and position
/// locks.
fn rig() -> Fixture {
    let mut tree = FakeLayers::default();
    let mut all = LayerInfo::new("All", LayerKind::Pixel);
    all.locks.all = true;
    tree.add(None, all, false);
    let mut pixels = LayerInfo::new("Pixels", LayerKind::Pixel);
    pixels.locks.pixels = true;
    tree.add(None, pixels, false);
    let mut background = LayerInfo::new("Background", LayerKind::Pixel);
    background.background = true;
    background.locks.transparency = true;
    background.locks.position = true;
    tree.add(None, background, false);
    let tree = Rc::new(RefCell::new(Tracked::new(tree)));
    let mut fixture = Fixture::new(move |ui| {
        let tree = tree.borrow();
        let _ = LayersPanel::new(&tree).show(ui);
    });
    fixture.room(Vec2::new(420.0, 560.0));
    fixture.settle();
    fixture
}

/// The glyphs the frame paints inside the lock indicator of `row`: each icon mesh's texture and the bounds of its
/// texture coordinates, which tell one icon's picture from another's.
fn lock_glyph(fixture: &mut Fixture, row: &str) -> Vec<(TextureId, [u32; 4])> {
    fn walk(shape: &Shape, cell: Rect, out: &mut Vec<(TextureId, [u32; 4])>) {
        match shape {
            Shape::Vec(shapes) => shapes.iter().for_each(|shape| walk(shape, cell, out)),
            Shape::Mesh(mesh) if cell.contains_rect(mesh.calc_bounds()) => {
                let uv = mesh.vertices.iter().fold(Rect::NOTHING, |r, v| r.union(Rect::from_min_max(v.uv, v.uv)));
                out.push((mesh.texture_id, [uv.min.x, uv.min.y, uv.max.x, uv.max.y].map(f32::to_bits)));
            }
            _ => {}
        }
    }
    let cell = fixture.by_label(&format!("Unlock {row}")).unwrap_or_else(|| panic!("no lock indicator on {row}")).rect;
    let mut out = Vec::new();
    for shape in fixture.frame_shapes() {
        walk(&shape, cell, &mut out);
    }
    assert!(!out.is_empty(), "{row} draws a lock");
    out
}

fn description(fixture: &Fixture, row: &str) -> String {
    let node = fixture.by_label(row).unwrap_or_else(|| panic!("no row {row}")).node;
    fixture.tree().description_of(node).unwrap_or_default().to_owned()
}

/// Lock All draws a different picture from the partial locks, which draw the same one; the descriptions say fully
/// or partly locked.
#[trial]
fn lock_all_shows_a_different_lock_from_a_partial_lock() {
    let mut fixture = rig();
    let all = lock_glyph(&mut fixture, "All");
    let pixels = lock_glyph(&mut fixture, "Pixels");
    let background = lock_glyph(&mut fixture, "Background");
    assert_ne!(all, pixels, "Lock All and a partial lock differ by their picture, not only their colour");
    assert_eq!(pixels, background, "every partial lock set shows the same outlined lock");

    assert!(description(&fixture, "All").contains("fully locked"), "{}", description(&fixture, "All"));
    for row in ["Pixels", "Background"] {
        let text = description(&fixture, row);
        assert!(text.contains("partly locked") && !text.contains("fully"), "{row}: {text}");
    }
}
