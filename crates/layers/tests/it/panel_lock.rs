//! A Layers row communicates whether Lock All or a partial lock is enabled.

use craft_layers::ui::mock::FakeLayers;
use craft_layers::ui::panel::LayersPanel;
use craft_layers::ui::tree::{LayerInfo, LayerKind, LayerLocks};
use craft_ui::contract::Tracked;
use craft_ui::testing::{Fixture, trial};
use egui::{Pos2, Shape, TextureId, Vec2};

fn lock_picture(fixture: &mut Fixture, layer: &str) -> (TextureId, Pos2) {
    let control = fixture.by_label(&format!("Unlock {layer}")).expect("the row has an unlock control");
    fixture
        .frame_shapes()
        .into_iter()
        .filter(|shape| control.rect.contains_rect(shape.visual_bounding_rect()))
        .find_map(|shape| match shape {
            Shape::Mesh(mesh) => mesh.vertices.first().map(|vertex| (mesh.texture_id, vertex.uv)),
            _ => None,
        })
        .expect("the unlock control paints an icon")
}

#[trial]
fn full_and_partial_locks_draw_distinct_icons_and_describe_their_scope() {
    let mut tree = FakeLayers::default();
    let add_row = |tree: &mut FakeLayers, name, locks| {
        let mut info = LayerInfo::new(name, LayerKind::Pixel);
        info.locks = locks;
        tree.add(None, info, false);
    };
    let mut full = LayerLocks::default();
    full.all = true;
    let mut background = LayerLocks::default();
    background.position = true;
    let mut mixed = LayerLocks::default();
    mixed.pixels = true;
    mixed.artboard = true;
    add_row(&mut tree, "Full", full);
    add_row(&mut tree, "Background", background);
    add_row(&mut tree, "Partial", mixed);
    add_row(&mut tree, "Unlocked", LayerLocks::default());
    let tree = Tracked::new(tree);
    let mut fixture = Fixture::new(move |ui| {
        let _ = LayersPanel::new(&tree).show(ui);
    });
    fixture.room(Vec2::new(420.0, 560.0));
    fixture.settle();

    for (name, expected) in [("Full", "fully locked"), ("Background", "partly locked"), ("Partial", "partly locked")] {
        let row = fixture.by_label(name).expect("the layer's row");
        let description = fixture.tree().description_of(row.node).expect("the layer's description");
        assert!(description.split(", ").any(|word| word == expected), "{name}: {description}");
    }
    let full_icon = lock_picture(&mut fixture, "Full");
    let partial_icon = lock_picture(&mut fixture, "Partial");
    assert_ne!(full_icon, partial_icon, "Lock All uses a different icon from partial locks");
    assert_eq!(lock_picture(&mut fixture, "Background"), partial_icon, "a Background position lock uses the partial icon");
    assert!(fixture.by_label("Unlock Unlocked").is_none());
}
