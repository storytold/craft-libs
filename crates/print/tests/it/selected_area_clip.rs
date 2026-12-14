//! Actual preview clipping in its owning UI: unlike a modal dialog, this component inherits its UI's clip.
use super::{PrintCrop, PrintPreview, PrintSheet};
use crate::integration::selected_area::{CROP_LABELS, painted_marker};
use craft_ui::contract::{Bind, Show as _};
use craft_ui::primitives::TextureCache;
use craft_ui::testing::{Fixture, trial};
use egui::{Color32, ColorImage, Key, Modifiers, Pos2, Rect, Shape, Vec2, pos2, vec2};
use std::cell::Cell;
use std::rc::Rc;

struct CropFixture {
    fixture: Fixture,
    crop: Rc<Cell<Rect>>,
    moves: Rc<Cell<usize>>,
    texture: Rc<Cell<Option<egui::TextureId>>>,
    view_clip: Rc<Cell<Option<Rect>>>,
    effective_clip: Rc<Cell<Rect>>,
}

fn rig_with(image: Rect, selected: Rect) -> CropFixture {
    let crop = Rc::new(Cell::new(selected));
    let current = crop.clone();
    let moves = Rc::new(Cell::new(0));
    let moved = moves.clone();
    let texture = Rc::new(Cell::new(None));
    let tex = texture.clone();
    let view_clip = Rc::new(Cell::new(None::<Rect>));
    let clipped = view_clip.clone();
    let effective_clip = Rc::new(Cell::new(Rect::NOTHING));
    let effective = effective_clip.clone();
    let mut fixture = Fixture::new(move |ui| {
        let id = TextureCache::texture(ui.ctx(), "crop-clip-fixture", || ColorImage::filled([20, 20], Color32::from_rgb(80, 140, 200)));
        tex.set(Some(id));
        let sheet = PrintSheet::new(vec2(300.0, 400.0), image, egui::load::SizedTexture::new(id, vec2(20.0, 20.0)), "Synthetic".into())
            .crop(PrintCrop::new(current.get(), vec2(1.0 / 600.0, 1.0 / 400.0)).unwrap());
        let outer_clip = ui.clip_rect();
        if let Some(clip) = clipped.get() {
            ui.set_clip_rect(outer_clip.intersect(clip));
        }
        effective.set(ui.clip_rect());
        let out = PrintPreview::new("Print preview image", &sheet, Bind::given(image.min)).show(ui);
        ui.set_clip_rect(outer_clip);
        moved.set(moved.get() + out.edit.events.len());
        if let Some(rect) = out.cropped {
            current.set(rect);
        }
    });
    fixture.room(vec2(1200.0, 900.0)).settle();
    CropFixture { fixture, crop, moves, texture, view_clip, effective_clip }
}

fn assert_actual_clip(f: &Fixture, requested: Rect, effective: Rect, painted: &[(Rect, Shape)]) {
    assert_eq!(effective, requested, "the same UI passes the requested clip to the actual preview");
    for label in CROP_LABELS {
        let target = f.by_label(label).unwrap();
        let mut found = false;
        for (clip, shape) in painted {
            if let Shape::Mesh(mesh) = shape
                && mesh.vertices.len() == 3
                && (mesh.calc_bounds().min - target.rect.min).length() < 0.05
                && (mesh.calc_bounds().max - target.rect.max).length() < 0.05
            {
                assert_eq!(*clip, requested, "{label}: its actual painted clip adopts the request");
                found = true;
            }
        }
        assert!(found, "{label}: the asserted access target has a real painted triangle");
    }
}

// Failure-only diagnostics retain the requested and actual per-edge geometry.
fn clip_diagnostics(f: &Fixture, requested: Rect, painted: &[(Rect, Shape)]) -> String {
    let preview = f.by_label("Print preview image");
    let edges: Vec<_> = CROP_LABELS
        .into_iter()
        .map(|name| {
            let target = f.by_label(name).map(|target| target.rect);
            let triangles: Vec<_> = painted
                .iter()
                .filter_map(|(clip, shape)| match shape {
                    Shape::Mesh(mesh)
                        if mesh.vertices.len() == 3
                            && target.is_some_and(|rect| {
                                (mesh.calc_bounds().min - rect.min).length() < 0.05 && (mesh.calc_bounds().max - rect.max).length() < 0.05
                            }) =>
                    {
                        Some((*clip, mesh.calc_bounds()))
                    }
                    _ => None,
                })
                .take(4)
                .collect();
            (name, target, triangles)
        })
        .collect();
    format!("requested outer clip={requested:?}; current preview={preview:?}; per-edge (label, AX rect, [(paint clip, triangle bounds)])={edges:?}")
}

#[trial]
fn partially_clipped_preview_uses_the_same_visible_handles_for_hits_response_and_paint() {
    let overhang = Rect::from_min_max(pos2(-300.0, -400.0), pos2(600.0, 800.0));
    let full = Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0));
    for (edge, label) in CROP_LABELS.into_iter().enumerate() {
        let CropFixture { fixture: mut f, crop, moves, texture, view_clip, effective_clip, .. } = rig_with(overhang, full);
        let preview = f.by_label("Print preview image").unwrap().rect;
        let clip = Rect::from_min_max(preview.min + preview.size() * vec2(0.3, 0.25), preview.max - preview.size() * vec2(0.2, 0.2));
        let preclip = f.by_label("Print preview image").unwrap().rect;
        for name in CROP_LABELS {
            assert!(preclip.contains_rect(f.by_label(name).unwrap().rect), "normal controls are visible before clipping");
        }
        view_clip.set(Some(clip));
        let painted = f.frame_clipped_shapes();
        assert_actual_clip(&f, clip, effective_clip.get(), &painted);
        for name in CROP_LABELS {
            let target = f.by_label(name).unwrap();
            assert!(clip.contains_rect(target.rect), "{}", clip_diagnostics(&f, clip, &painted));
            painted_marker(&mut f, texture.get().unwrap(), target.rect);
        }
        let target = f.by_label(label).unwrap();
        let delta = if edge < 2 { vec2(if edge == 0 { 10.0 } else { -10.0 }, 0.0) } else { vec2(0.0, if edge == 2 { 10.0 } else { -10.0 }) };
        f.drag_hold_at(target.center(), delta).settle();
        assert_ne!(crop.get(), full, "the visible proxy is the real press target: edge {edge}");
        assert_eq!(moves.get(), 0);
        f.key(Key::Escape, Modifiers::NONE).settle();
        assert_eq!(crop.get(), full);
    }
}

#[trial]
fn thin_fractional_clip_keeps_original_corner_controls_and_distinct_proxies() {
    let full = Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0));
    let paper = Rect::from_min_size(Pos2::ZERO, vec2(300.0, 400.0));
    for (edge, label) in CROP_LABELS.into_iter().enumerate() {
        let CropFixture { fixture: mut f, crop, moves, texture, view_clip, effective_clip, .. } = rig_with(paper, full);
        let original = f.by_label("Crop left edge").unwrap().center();
        let clip = Rect::from_min_size(original - vec2(4.375, 4.625), vec2(38.125, 14.375));
        let preclip = f.by_label("Print preview image").unwrap().rect;
        for name in CROP_LABELS {
            assert!(preclip.contains_rect(f.by_label(name).unwrap().rect), "normal controls are visible before clipping");
        }
        view_clip.set(Some(clip));
        let painted = f.frame_clipped_shapes();
        assert_actual_clip(&f, clip, effective_clip.get(), &painted);
        assert_eq!(f.by_label("Crop left edge").unwrap().center(), original);
        assert_eq!(f.by_label("Crop top edge").unwrap().center(), original);
        for name in CROP_LABELS {
            let target = f.by_label(name).unwrap();
            assert!(target.rect.is_positive() && clip.contains_rect(target.rect), "{}", clip_diagnostics(&f, clip, &painted));
            painted_marker(&mut f, texture.get().unwrap(), target.rect);
        }
        let target = f.by_label(label).unwrap();
        let half = target.rect.width() / 2.0;
        let at = match edge {
            0 => target.center() + vec2(half * 0.5, -half * 0.75),
            2 => target.center() + vec2(-half * 0.75, half * 0.5),
            _ => target.center(),
        };
        let delta = if edge < 2 { vec2(if edge == 0 { 10.0 } else { -10.0 }, 0.0) } else { vec2(0.0, if edge == 2 { 10.0 } else { -10.0 }) };
        f.drag_hold_at(at, delta).settle();
        assert_ne!(crop.get(), full, "edge {edge} remains a real target in the fractional clip");
        assert_eq!(moves.get(), 0);
        f.key(Key::Escape, Modifiers::NONE).settle();
        assert_eq!(crop.get(), full);
    }
}
