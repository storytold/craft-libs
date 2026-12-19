//! The ghost layer's value readout beside the pointer: it stays inside the window at its edges.

use craft_ui::contract::ghost;
use craft_ui::runtime::env::{Env, Label};
use craft_ui::testing::{Frames, trial};
use egui::{Pos2, Rect, Shape, Ui, Vec2};

/// The bounds of every text the readout paints this frame, with the pointer at `at`.
fn readout_texts(frames: &mut Frames, at: Pos2) -> Vec<Rect> {
    let rows = [(Label::Static("Layer"), "A long layer name to pick".to_owned()), (Label::Static("Texture set"), "Body".to_owned())];
    let mut show = |ui: &mut Ui| {
        let root = Env::of_root(ui.ctx());
        ghost::readout(ui.ctx(), &root.view(), at, &rows);
    };
    frames.frame(vec![], &mut show);
    let shapes = frames.frame_shapes(&mut show);
    shapes.iter().filter(|shape| matches!(shape, Shape::Text(_))).map(Shape::visual_bounding_rect).collect()
}

/// A readout asked for at any edge or corner of the window lies wholly inside it; in open room it sits below and toward
/// the reading end of the pointer, and at the end edge it flips to the pointer's other side.
#[trial]
fn the_readout_stays_inside_the_window_at_its_edges_and_corners() {
    let size = Vec2::new(400.0, 300.0);
    let mut frames = Frames::new();
    frames.window(size);
    let window = Rect::from_min_size(Pos2::ZERO, size);
    let points = [
        Pos2::new(1.0, 1.0),
        Pos2::new(size.x - 1.0, 1.0),
        Pos2::new(1.0, size.y - 1.0),
        Pos2::new(size.x - 1.0, size.y - 1.0),
        Pos2::new(size.x / 2.0, size.y - 1.0),
        Pos2::new(size.x - 1.0, size.y / 2.0),
    ];
    for at in points {
        let texts = readout_texts(&mut frames, at);
        assert!(!texts.is_empty(), "the readout paints its rows at {at:?}");
        for text in &texts {
            assert!(window.expand(0.5).contains_rect(*text), "a readout text at {at:?} leaves the window: {text:?} not in {window:?}");
        }
    }

    let open = Pos2::new(100.0, 100.0);
    let texts = readout_texts(&mut frames, open);
    assert!(!texts.is_empty(), "the readout paints its rows in open room");
    assert!(
        texts.iter().all(|text| text.min.x > open.x && text.min.y > open.y),
        "in open room the readout sits below and right of the pointer: {texts:?}"
    );

    let end = Pos2::new(size.x - 5.0, size.y / 2.0);
    let texts = readout_texts(&mut frames, end);
    assert!(!texts.is_empty(), "the readout paints its rows at the end edge");
    assert!(texts.iter().all(|text| text.max.x < end.x), "at the end edge the readout flips to the start side of the pointer: {texts:?}");
}
