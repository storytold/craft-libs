//! `LayersPanel` at No Thumbnails: every layer row keeps a glyph of its kind where its picture was (photocraft#20345),
//! and a right-click on it opens the thumbnail's menu (photocraft#23461).

use craft_layers::testing;
use craft_layers::ui::mock::FakeLayers;
use craft_layers::ui::options::LayersSettings;
use craft_layers::ui::panel::{LayersPanel, MenuTarget};
use craft_layers::ui::tree::{LayerInfo, LayerKind, LayerPart, LayerRowKey, ThumbBadge};
use craft_ui::contract::{Entry, Tracked};
use craft_ui::list::ThumbSize;
use craft_ui::testing::{Fixture, pointer, trial};
use egui::{Rect, Shape, TextureId, Vec2};
use std::cell::RefCell;
use std::rc::Rc;

/// An icon the frame paints: its texture and the bounds of its texture coordinates, which tell one picture from
/// another, with where it sits.
type Icon = ((TextureId, [u32; 4]), Rect);

/// The icons painted inside `row`'s rect, left to right; text is left out (it lives on the font texture).
fn icons(fixture: &Fixture, shapes: &[Shape], row: &str) -> Vec<Icon> {
    fn walk(shape: &Shape, cell: Rect, out: &mut Vec<Icon>) {
        match shape {
            Shape::Vec(shapes) => shapes.iter().for_each(|shape| walk(shape, cell, out)),
            Shape::Mesh(mesh) if mesh.texture_id != TextureId::default() && cell.contains_rect(mesh.calc_bounds()) => {
                let uv = mesh.vertices.iter().fold(Rect::NOTHING, |r, v| r.union(Rect::from_min_max(v.uv, v.uv)));
                out.push(((mesh.texture_id, [uv.min.x, uv.min.y, uv.max.x, uv.max.y].map(f32::to_bits)), mesh.calc_bounds()));
            }
            _ => {}
        }
    }
    let cell = fixture.by_label(row).unwrap_or_else(|| panic!("no row {row}")).rect;
    let mut out = Vec::new();
    shapes.iter().for_each(|shape| walk(shape, cell, &mut out));
    out.sort_by(|a, b| a.1.left().total_cmp(&b.1.left()));
    out
}

/// A pixel layer shows a brush where its picture was, a clipped one the same glyph right of its clip arrow; a video
/// layer, a type layer and a group each show a glyph of their own, and the row still names the kind in words.
#[trial]
fn no_thumbnails_shows_a_kind_glyph_on_every_layer_row() {
    let mut tree = FakeLayers::default();
    let layer = |name: &str, kind: LayerKind| LayerInfo::new(name, kind);
    let mut clipped = layer("Clipped", LayerKind::Pixel);
    clipped.clipped = true;
    let mut video = layer("Clip", LayerKind::Pixel);
    video.thumb_badge = Some(ThumbBadge::Video);
    for info in [clipped, layer("Red", LayerKind::Pixel), video, layer("Title", LayerKind::Text), layer("Set", LayerKind::Group)] {
        tree.add(None, info, false);
    }
    let tree = Tracked::new(tree);
    let mut settings = LayersSettings::default();
    settings.options.thumbnail_size = ThumbSize::None;
    let mut fixture = Fixture::new(move |ui| {
        let _ = LayersPanel::new(&tree).settings(&settings).show(ui);
    });
    fixture.room(Vec2::new(420.0, 560.0));
    fixture.settle();
    let shapes = fixture.frame_shapes();

    // Every row starts with its eye, the same picture on each; the kind glyph is the icon after it.
    let glyph = |row: &str| {
        let icons = icons(&fixture, &shapes, row);
        assert!(icons.len() >= 2, "{row}: an eye and a kind glyph: {icons:?}");
        icons[1]
    };
    let (red, clipped, video, text, group) = (glyph("Red"), glyph("Clipped"), glyph("Clip"), glyph("Title"), glyph("Set"));
    assert_eq!(red.0, clipped.0, "a clipped pixel layer shows the same glyph");
    assert!(clipped.1.left() > red.1.left(), "the clipped row's glyph sits right of its clip arrow: {clipped:?} vs {red:?}");
    for (what, other) in [("a video layer", video), ("a type layer", text), ("a group", group)] {
        assert_ne!(red.0, other.0, "{what} has a glyph of its own");
    }
    assert_ne!(video.0, text.0, "the video and type glyphs differ");

    let said = |row: &str| fixture.tree().description_of(fixture.by_label(row).expect("row").node).unwrap_or_default().to_owned();
    assert!(said("Red").contains("pixel layer"), "{}", said("Red"));
    assert!(said("Clip").contains("video layer"), "{}", said("Clip"));
}

/// With No Thumbnails the kind glyph stands in for the thumbnail: a right-click on it opens the row menu aimed at the
/// layer's picture, as a right-click on the thumbnail does, so the host can offer the thumbnail sizes there; a
/// right-click on the name still opens the plain row menu.
#[trial]
fn a_right_click_on_the_kind_glyph_opens_the_thumbnail_menu() {
    for (name, kind) in [("Red", LayerKind::Pixel), ("Set", LayerKind::Group)] {
        for on_glyph in [true, false] {
            let mut tree = FakeLayers::default();
            let id = tree.add(None, LayerInfo::new(name, kind), false);
            let tree = Tracked::new(tree);
            let mut settings = LayersSettings::default();
            settings.options.thumbnail_size = ThumbSize::None;
            let asked: Rc<RefCell<Vec<MenuTarget<u32>>>> = Rc::default();
            let menus = Rc::clone(&asked);
            let mut fixture = Fixture::new(move |ui| {
                let _ = LayersPanel::new(&tree)
                    .settings(&settings)
                    .row_menu(|target| {
                        menus.borrow_mut().push(target.clone());
                        vec![Entry::new(String::from("rename"), "Rename Layer…").into()]
                    })
                    .show(ui);
            });
            fixture.room(Vec2::new(420.0, 560.0));
            fixture.settle();
            let row = fixture.by_label(name).unwrap_or_else(|| panic!("no row {name}"));
            let at = if on_glyph {
                testing::icon_rect(fixture.ctx(), row.node.into()).unwrap_or_else(|| panic!("{name}: no kind glyph")).center()
            } else {
                row.center()
            };
            fixture.frame(vec![pointer::moved(at)]);
            fixture.frame(vec![pointer::secondary(at, true)]);
            fixture.frame(vec![pointer::secondary(at, false)]);
            fixture.idle(3);
            let asked = asked.borrow();
            let target = asked.last().unwrap_or_else(|| panic!("{name}: the row opened its menu"));
            assert_eq!(target.row, Some(LayerRowKey::Layer(id)), "{name}");
            let want = on_glyph.then_some(LayerPart::Pixels);
            assert_eq!(target.part, want, "{name}: the glyph stands in for the thumbnail, the name opens the row menu");
        }
    }
}
