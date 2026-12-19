//! `LayersPanel` lock indicator: Lock All shows a filled lock, a partial lock set an outlined one, and the row's
//! description says which (photocraft#20351). The app's lock hint follows "Unlock {row}" in the indicator's name and
//! tooltip (photocraft#6740).

use craft_layers::ui::mock::FakeLayers;
use craft_layers::ui::panel::LayersPanel;
use craft_layers::ui::tree::{LayerInfo, LayerKind};
use craft_ui::contract::Tracked;
use craft_ui::contract::tooltip::DELAY;
use craft_ui::runtime::access::Role;
use craft_ui::testing::pointer::moved;
use craft_ui::testing::{Fixture, Target, trial};
use egui::{Event, Rect, Shape, TextureId, Vec2};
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
    shown(tree)
}

/// The panel over `tree`, settled.
fn shown(tree: FakeLayers) -> Fixture {
    let tree = Rc::new(RefCell::new(Tracked::new(tree)));
    let mut fixture = Fixture::new(move |ui| {
        let tree = tree.borrow();
        let _ = LayersPanel::new(&tree).show(ui);
    });
    fixture.room(Vec2::new(420.0, 560.0));
    fixture.settle();
    fixture
}

/// The app's lock hint in the trials below: one word, so a tooltip that wraps cannot split it.
const HINT: &str = "paintable";

/// A Background with its partial lock and the app's hint, and "Plain" with Lock All and an empty hint.
fn hinted() -> Fixture {
    let mut tree = FakeLayers::default();
    let mut background = LayerInfo::new("Background", LayerKind::Pixel);
    background.background = true;
    background.locks.transparency = true;
    background.locks.position = true;
    background.lock_hint = Some(HINT.to_owned());
    tree.add(None, background, false);
    let mut plain = LayerInfo::new("Plain", LayerKind::Pixel);
    plain.locks.all = true;
    plain.lock_hint = Some(String::new());
    tree.add(None, plain, false);
    shown(tree)
}

/// The buttons whose name starts with `start`, with their names.
fn buttons_named(fixture: &Fixture, start: &str) -> Vec<(Target, String)> {
    fixture
        .by_role(Role::BUTTON)
        .into_iter()
        .filter_map(|target| {
            let name = fixture.tree().name_of(target.node)?.to_owned();
            name.starts_with(start).then_some((target, name))
        })
        .collect()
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

/// The hint follows "Unlock {row}" in the lock indicator's name, so a screen reader hears what the lock means; an
/// empty hint leaves the plain name.
#[trial]
fn a_lock_hint_follows_unlock_in_the_indicators_name() {
    let fixture = hinted();
    let named = buttons_named(&fixture, "Unlock Background");
    assert_eq!(named.len(), 1, "one lock indicator on the Background: {named:?}");
    let name = &named[0].1;
    assert!(name.contains(HINT) && name.len() > "Unlock Background".len() + HINT.len(), "the name keeps Unlock and adds the hint: {name}");
    assert!(fixture.by_label("Unlock Plain").is_some(), "an empty hint names the indicator as before");
    assert!(buttons_named(&fixture, "Unlock Plain").iter().all(|(_, name)| !name.contains(HINT)), "the hint is the Background's own");
}

/// The lock indicator's tooltip shows the hint while the pointer rests on it, and only then.
#[trial]
fn a_lock_hint_shows_in_the_indicators_tooltip() {
    let mut fixture = hinted();
    let painted = |fixture: &Fixture| fixture.texts().iter().any(|run| run.text.contains(HINT));
    assert!(!painted(&fixture), "the row does not paint the hint");
    let lock = buttons_named(&fixture, "Unlock Background").first().map(|(target, _)| target.rect).expect("the Background's lock indicator");
    fixture.frame(vec![moved(lock.center())]);
    fixture.advance(DELAY);
    fixture.settle();
    let texts: Vec<String> = fixture.texts().iter().map(|run| run.text.clone()).collect();
    assert!(painted(&fixture), "the lock's tooltip shows the hint: {texts:?}");
    fixture.frame(vec![Event::PointerGone]);
    fixture.advance(1.0);
    fixture.settle();
    assert!(!painted(&fixture), "the hint leaves with the pointer");
}
