//! Actual preview clipping in its owning UI: unlike a modal dialog, this component inherits its UI's clip.
// This file is also compiled directly below the production UI module for private component access.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
use super::{PrintCrop, PrintPreview, PrintSheet};
use crate::integration::selected_area::{CROP_LABELS, painted_marker};
use craft_ui::contract::{Bind, Show as _};
use craft_ui::primitives::TextureCache;
use craft_ui::testing::{Fixture, trial};
use egui::{Color32, ColorImage, Key, Modifiers, Pos2, Rect, Shape, pos2, vec2};
use std::cell::Cell;
use std::rc::Rc;

struct CropFixture {
    fixture: Fixture,
    crop: Rc<Cell<Rect>>,
    moves: Rc<Cell<usize>>,
    texture: Rc<Cell<Option<egui::TextureId>>>,
    view_clip: Rc<Cell<Option<Rect>>>,
    effective_clip: Rc<Cell<Rect>>,
    source: Rc<Cell<Option<u64>>>,
    other_picture: Rc<Cell<bool>>,
    crop_proposals: Rc<Cell<usize>>,
    minimum: Rc<Cell<egui::Vec2>>,
    paper: Rc<Cell<egui::Vec2>>,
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
    let source = Rc::new(Cell::new(None));
    let source_in = source.clone();
    let other_picture = Rc::new(Cell::new(false));
    let other_in = other_picture.clone();
    let crop_proposals = Rc::new(Cell::new(0));
    let proposals_in = crop_proposals.clone();
    let minimum = Rc::new(Cell::new(vec2(1.0 / 600.0, 1.0 / 400.0)));
    let minimum_in = minimum.clone();
    let paper = Rc::new(Cell::new(vec2(300.0, 400.0)));
    let paper_in = paper.clone();
    let mut fixture = Fixture::new(move |ui| {
        let id = TextureCache::texture(ui.ctx(), "crop-clip-fixture", || ColorImage::filled([20, 20], Color32::from_rgb(80, 140, 200)));
        let id = if other_in.get() {
            TextureCache::texture(ui.ctx(), "crop-clip-other-image", || ColorImage::filled([20, 20], Color32::from_rgb(150, 80, 30)))
        } else {
            id
        };
        tex.set(Some(id));
        let mut sheet = PrintSheet::new(paper_in.get(), image, egui::load::SizedTexture::new(id, vec2(20.0, 20.0)), "Synthetic".into())
            .crop(PrintCrop::new(current.get(), minimum_in.get()).unwrap());
        if let Some(generation) = source_in.get() {
            sheet = sheet.crop_source(generation);
        }
        let outer_clip = ui.clip_rect();
        if let Some(clip) = clipped.get() {
            ui.set_clip_rect(outer_clip.intersect(clip));
        }
        effective.set(ui.clip_rect());
        let out = PrintPreview::new("Print preview image", &sheet, Bind::given(image.min)).show(ui);
        ui.set_clip_rect(outer_clip);
        moved.set(moved.get() + out.edit.events.len());
        if let Some(rect) = out.cropped {
            proposals_in.set(proposals_in.get() + 1);
            current.set(rect);
        }
    });
    fixture.room(vec2(1200.0, 900.0)).settle();
    CropFixture { fixture, crop, moves, texture, view_clip, effective_clip, source, other_picture, crop_proposals, minimum, paper }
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

#[trial]
fn expanding_clip_after_down_preserves_the_acquired_proxy_travel_mapping() {
    let image = Rect::from_min_size(Pos2::ZERO, vec2(300.0, 400.0));
    let selected = Rect::from_min_max(pos2(0.2, 0.25), pos2(0.8, 0.75));
    let CropFixture { fixture: mut f, crop, view_clip, .. } = rig_with(image, selected);
    let preview = f.by_label("Print preview image").unwrap().rect;
    let original = f.by_label("Crop left edge").unwrap().center();
    let right = f.by_label("Crop right edge").unwrap().center();
    let image_width = (right.x - original.x) / selected.width();
    let clip = Rect::from_min_max(preview.min + preview.size() * vec2(0.4, 0.3), preview.max);
    view_clip.set(Some(clip));
    f.settle();
    let proxy = f.by_label("Crop left edge").unwrap();
    assert!(proxy.center().distance(original) > 1.0, "the press must acquire a displaced proxy");
    f.press(&proxy);
    view_clip.set(None);
    f.settle();
    let travel = vec2(12.0, 0.0);
    f.frame(vec![egui::Event::PointerMoved(proxy.center() + travel)]).settle();
    let expected = selected.left() + travel.x / image_width;
    assert!((crop.get().left() - expected).abs() < 1e-5, "the same press uses relative travel after clip expansion");
    assert_eq!(crop.get().max, selected.max);
    f.key(Key::Escape, Modifiers::NONE).settle();
    assert_eq!(crop.get(), selected);
}

#[trial]
fn replacing_a_crop_source_while_held_never_restores_the_previous_images_crop() {
    for reuse_texture in [false, true] {
        let image = Rect::from_min_size(Pos2::ZERO, vec2(300.0, 400.0));
        let selected = Rect::from_min_max(pos2(0.2, 0.25), pos2(0.8, 0.75));
        let CropFixture { fixture: mut f, crop, source, other_picture, crop_proposals, .. } = rig_with(image, selected);
        if reuse_texture {
            source.set(Some(1));
            f.settle();
        }
        let left = f.by_label("Crop left edge").unwrap();
        f.drag_hold_at(left.center(), vec2(12.0, 0.0)).settle();
        assert_ne!(crop.get(), selected, "the original image has a real active crop drag");
        let replacement = Rect::from_min_max(pos2(0.1, 0.1), pos2(0.9, 0.9));
        crop.set(replacement);
        if reuse_texture {
            source.set(Some(2));
        } else {
            other_picture.set(true);
        }
        let count = crop_proposals.get();
        f.settle();
        f.key(Key::Escape, Modifiers::NONE).settle();
        assert_eq!(crop.get(), replacement, "cancel must not publish the old image's opening crop");
        assert_eq!(crop_proposals.get(), count, "replacement and cancel emit no old-source proposal");
    }
}

#[trial]
fn crop_markers_are_tab_stops_and_keyboard_adjustments_use_the_same_edge_clamp() {
    let image = Rect::from_min_size(Pos2::ZERO, vec2(300.0, 400.0));
    let selected = Rect::from_min_max(pos2(0.2, 0.25), pos2(0.8, 0.75));
    let CropFixture { fixture: mut f, crop, moves, .. } = rig_with(image, selected);
    f.key(Key::Tab, Modifiers::NONE).settle();
    assert_eq!(f.focused_stop().and_then(|(_, part)| part).map(|part| part.key), Some(super::CROP_EDGES[0]));
    let left = f.by_label("Crop left edge").unwrap().center();
    assert!(f.frame_shapes().iter().any(|shape| {
        matches!(shape, Shape::Path(path) if path.closed && path.points.len() == 3 && path.stroke.width > 0.0 && Rect::from_points(&path.points).contains(left))
    }), "keyboard focus outlines the active triangle");
    f.key(Key::ArrowRight, Modifiers::NONE).settle();
    assert!(crop.get().left() > selected.left());
    assert_eq!(crop.get().max, selected.max);
    assert_eq!(crop.get().top(), selected.top());
    f.key(Key::Tab, Modifiers::NONE).settle();
    assert_eq!(f.focused_stop().and_then(|(_, part)| part).map(|part| part.key), Some(super::CROP_EDGES[1]));
    // A near-minimum span exercises the exact same crossing clamp as a pointer drag.
    let tight = Rect::from_min_max(pos2(0.2, 0.25), pos2(0.2 + 1.5 / 600.0, 0.75));
    crop.set(tight);
    f.settle();
    f.key(Key::ArrowLeft, Modifiers::NONE).settle();
    assert!(crop.get().right() < tight.right(), "the right-edge key must actually produce an inward edit");
    assert!((crop.get().width() - 1.0 / 600.0).abs() < 1e-6);
    assert_eq!(crop.get().min, tight.min);
    assert_eq!(crop.get().bottom(), tight.bottom());
    assert_eq!(moves.get(), 0, "keyboard crop editing never moves the whole image");
}

#[trial]
fn switching_away_and_back_while_held_cannot_revive_an_invalidated_crop_gesture() {
    let image = Rect::from_min_size(Pos2::ZERO, vec2(300.0, 400.0));
    let selected = Rect::from_min_max(pos2(0.2, 0.25), pos2(0.8, 0.75));
    let CropFixture { fixture: mut f, crop, source, crop_proposals, .. } = rig_with(image, selected);
    source.set(Some(1));
    f.settle();
    let left = f.by_label("Crop left edge").unwrap();
    f.drag_hold_at(left.center(), vec2(12.0, 0.0)).settle();
    let edited = crop.get();
    assert_ne!(edited, selected);
    let count = crop_proposals.get();
    source.set(Some(2));
    f.settle();
    source.set(Some(1));
    f.settle();
    f.frame(vec![egui::Event::PointerMoved(left.center() + vec2(24.0, 0.0))]).settle();
    f.key(Key::Escape, Modifiers::NONE).settle();
    assert_eq!(crop.get(), edited, "neither continuation nor cancel may revive the invalidated snapshot");
    assert_eq!(crop_proposals.get(), count);
}

#[trial]
fn a_raw_down_move_release_batch_acquires_then_commits_the_crop_without_losing_its_origin() {
    let image = Rect::from_min_size(Pos2::ZERO, vec2(300.0, 400.0));
    let selected = Rect::from_min_max(pos2(0.2, 0.25), pos2(0.8, 0.75));
    let CropFixture { fixture: mut f, crop, crop_proposals, .. } = rig_with(image, selected);
    let left = f.by_label("Crop left edge").unwrap();
    let right = f.by_label("Crop right edge").unwrap();
    let image_width = (right.center().x - left.center().x) / selected.width();
    let origin = left.center();
    let end = origin + vec2(12.0, 0.0);
    f.frame(vec![
        egui::Event::PointerMoved(origin),
        egui::Event::PointerButton { pos: origin, button: egui::PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE },
        egui::Event::PointerMoved(end),
        egui::Event::PointerButton { pos: end, button: egui::PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE },
    ])
    .settle();
    assert!((crop.get().left() - selected.left() - 12.0 / image_width).abs() < 1e-5);
    assert_eq!(crop.get().max, selected.max);
    let committed = crop.get();
    let count = crop_proposals.get();
    f.key(Key::Escape, Modifiers::NONE).settle();
    assert_eq!(crop.get(), committed);
    assert_eq!(crop_proposals.get(), count, "a completed batch leaves no rollback snapshot");
}

#[trial]
fn a_proxy_drag_keeps_current_orthogonal_edges_but_escape_restores_its_opening_crop() {
    let image = Rect::from_min_size(Pos2::ZERO, vec2(300.0, 400.0));
    let selected = Rect::from_min_max(pos2(0.2, 0.25), pos2(0.8, 0.75));
    let CropFixture { fixture: mut f, crop, view_clip, .. } = rig_with(image, selected);
    let preview = f.by_label("Print preview image").unwrap().rect;
    let original = f.by_label("Crop left edge").unwrap().center();
    view_clip.set(Some(Rect::from_min_max(preview.min + preview.size() * vec2(0.4, 0.3), preview.max)));
    f.settle();
    let proxy = f.by_label("Crop left edge").unwrap();
    assert!(proxy.center().distance(original) > 1.0);
    f.drag_hold_at(proxy.center(), vec2(12.0, 0.0)).settle();
    let mut changed = crop.get();
    changed.max.y = 0.65;
    crop.set(changed);
    f.frame(vec![egui::Event::PointerMoved(proxy.center() + vec2(24.0, 0.0))]).settle();
    assert!(crop.get().left() > changed.left());
    assert_eq!(crop.get().bottom(), changed.bottom(), "the held left proxy must not overwrite the host's bottom edit");
    assert_eq!(crop.get().right(), changed.right());
    f.key(Key::Escape, Modifiers::NONE).settle();
    assert_eq!(crop.get(), selected, "the opening rectangle remains the explicit rollback target");
}

#[trial]
fn sub_ulp_crop_minimum_clamps_remain_positive_and_the_same_drag_can_move_outward() {
    let image = Rect::from_min_size(Pos2::ZERO, vec2(300.0, 400.0));
    let selected = Rect::from_min_max(pos2(0.5, 0.5), pos2(0.875, 0.875));
    let tiny = 2.0_f32.powi(-25);
    for (edge, label) in CROP_LABELS.into_iter().enumerate() {
        let CropFixture { fixture: mut f, crop, minimum, .. } = rig_with(image, selected);
        minimum.set(vec2(tiny, tiny));
        f.settle();
        let target = f.by_label(label).unwrap();
        let inward = match edge {
            0 => vec2(1000.0, 0.0),
            1 => vec2(-1000.0, 0.0),
            2 => vec2(0.0, 1000.0),
            _ => vec2(0.0, -1000.0),
        };
        f.drag_hold_at(target.center(), inward).settle();
        let tight = crop.get();
        assert!(tight.is_positive(), "edge {edge}: inward clamp keeps a representable area");
        let span = if edge < 2 { f64::from(tight.max.x) - f64::from(tight.min.x) } else { f64::from(tight.max.y) - f64::from(tight.min.y) };
        assert!(span >= f64::from(tiny) && span < f64::from(selected.width()), "edge {edge}: a real inward proposal preserves the minimum");
        f.frame(vec![egui::Event::PointerMoved(target.center())]).settle();
        let recovered = crop.get();
        assert!(
            if edge < 2 { recovered.width() > tight.width() } else { recovered.height() > tight.height() },
            "a started drag remains movable outward"
        );
        f.key(Key::Escape, Modifiers::NONE).settle();
        assert_eq!(crop.get(), selected);
        f.release_at(target.center()).settle();
        let target = f.by_label(label).unwrap();
        f.access(craft_ui::testing::focus::AccessActionKind::Focus, &target).settle();
        let key = match edge {
            0 => Key::ArrowRight,
            1 => Key::ArrowLeft,
            2 => Key::ArrowDown,
            _ => Key::ArrowUp,
        };
        f.key(key, Modifiers::NONE).settle();
        assert_ne!(crop.get(), selected, "edge {edge}: sub-ULP keyboard steps still edit representably");
        assert!(crop.get().is_positive());
    }
}

#[trial]
fn crop_numeric_access_actions_report_values_and_share_the_edge_clamp() {
    use craft_ui::testing::focus::AccessActionKind;
    let image = Rect::from_min_size(Pos2::ZERO, vec2(300.0, 400.0));
    let selected = Rect::from_min_max(pos2(0.2, 0.25), pos2(0.8, 0.75));
    let CropFixture { fixture: mut f, crop, moves, .. } = rig_with(image, selected);
    for (edge, label) in CROP_LABELS.into_iter().enumerate() {
        let target = f.by_label(label).unwrap();
        assert_eq!(f.tree().role_of(target.node), Some(craft_ui::contract::Role::SLIDER));
        let numeric = f.tree().numeric_of(target.node).expect("each crop edge exposes its numeric position and limits");
        assert!(numeric.value.is_some() && numeric.step.is_some());
        let before = crop.get();
        let action = if edge == 0 || edge == 2 { AccessActionKind::Increment } else { AccessActionKind::Decrement };
        f.access(action, &target).settle();
        assert_ne!(crop.get(), before, "edge {edge}: an accessibility adjustment must perform a real edit");
        let target = f.by_label(label).unwrap();
        f.access(AccessActionKind::SetValue(if edge == 0 || edge == 2 { 2.0 } else { -1.0 }), &target).settle();
        assert!(crop.get().is_positive(), "access SetValue uses the same crossing clamp");
        crop.set(selected);
        f.settle();
    }
    let left = f.by_label("Crop left edge").unwrap();
    let bottom = f.by_label("Crop bottom edge").unwrap();
    f.frame(vec![
        craft_ui::testing::focus::access_request_on(AccessActionKind::SetValue(0.3), &left),
        craft_ui::testing::focus::access_request_on(AccessActionKind::Decrement, &bottom),
    ])
    .settle();
    assert!((crop.get().left() - 0.3).abs() < 1e-6);
    assert!(crop.get().bottom() < selected.bottom(), "mixed AX requests retain both addressed edge edits");
    assert_eq!(crop.get().right(), selected.right());
    assert_eq!(crop.get().top(), selected.top());
    assert_eq!(moves.get(), 0);
}

#[trial]
fn crop_numeric_same_pass_values_and_steps_keep_native_target_and_arrival_order() {
    use craft_ui::testing::focus::{AccessActionKind, access_request_on};
    let image = Rect::from_min_size(Pos2::ZERO, vec2(300.0, 400.0));
    let selected = Rect::from_min_max(pos2(0.2, 0.25), pos2(0.8, 0.75));
    let CropFixture { fixture: mut f, crop, moves, .. } = rig_with(image, selected);
    let left = f.by_label("Crop left edge").unwrap();
    let bottom = f.by_label("Crop bottom edge").unwrap();
    f.frame(vec![access_request_on(AccessActionKind::SetValue(0.3), &left), access_request_on(AccessActionKind::SetValue(0.65), &bottom)]).settle();
    assert!((crop.get().left() - 0.3).abs() < 1e-6);
    assert!((crop.get().bottom() - 0.65).abs() < 1e-6, "both same-owner SetValue targets survive");
    assert_eq!(crop.get().top(), selected.top());
    assert_eq!(crop.get().right(), selected.right());

    crop.set(selected);
    f.settle();
    let left = f.by_label("Crop left edge").unwrap();
    let right = f.by_label("Crop right edge").unwrap();
    f.frame(vec![access_request_on(AccessActionKind::SetValue(0.25), &right), access_request_on(AccessActionKind::SetValue(0.3), &left)]).settle();
    assert!((crop.get().right() - 0.25).abs() < 1e-6, "right moves before the left clamps against it");
    assert!(crop.get().left() < crop.get().right() && crop.get().left() > selected.left());

    crop.set(selected);
    f.settle();
    let left = f.by_label("Crop left edge").unwrap();
    f.frame(vec![
        access_request_on(AccessActionKind::SetValue(0.3), &left),
        access_request_on(AccessActionKind::Increment, &left),
        access_request_on(AccessActionKind::SetValue(0.4), &left),
    ])
    .settle();
    assert!((crop.get().left() - 0.4).abs() < 1e-6, "a later same-edge value follows the earlier step");
    let left = f.by_label("Crop left edge").unwrap();
    f.frame(vec![access_request_on(AccessActionKind::Decrement, &left), access_request_on(AccessActionKind::SetValue(0.3), &left)]).settle();
    assert!((crop.get().left() - 0.3).abs() < 1e-6, "a step before a value is not replayed after it");
    let left = f.by_label("Crop left edge").unwrap();
    f.frame(vec![access_request_on(AccessActionKind::SetValue(0.3), &left), access_request_on(AccessActionKind::Increment, &left)]).settle();
    assert!((crop.get().left() - (0.3 + 1.0 / 600.0)).abs() < 1e-6, "a following increment must act on the set value");
    assert_eq!(moves.get(), 0, "numeric requests do not move the paper");
}

#[trial]
fn capped_crop_minimum_keeps_each_current_edge_inside_its_advertised_range() {
    use craft_ui::testing::focus::AccessActionKind;
    let image = Rect::from_min_size(Pos2::ZERO, vec2(300.0, 400.0));
    for (start, end) in [(0.2, 0.8), (0.1, 0.9), (0.25, 0.75), (2.0_f32.powi(-55), 1.0)] {
        let selected = Rect::from_min_max(pos2(start, start), pos2(end, end));
        let exact_span = f64::from(end) - f64::from(start);
        let CropFixture { fixture: mut f, crop, minimum, .. } = rig_with(image, selected);
        minimum.set(vec2(1.0, 1.0));
        f.settle();
        for label in CROP_LABELS {
            let target = f.by_label(label).unwrap();
            let numeric = f.tree().numeric_of(target.node).unwrap();
            let current = numeric.value.unwrap();
            assert!(numeric.range.contains(&current), "{label}: {current} must be inside {:?}", numeric.range);
            assert!(numeric.step.is_some_and(|step| step > 0.0 && step <= exact_span));
            f.access(AccessActionKind::SetValue(current), &target).settle();
            assert_eq!(crop.get(), selected, "setting the current {label} must not move its opposing edge");
        }
    }
}

#[trial]
fn hosted_crop_queue_preserves_feedback_and_discards_only_replaced_or_unavailable_sources() {
    use super::HostedPrint;
    use crate::ui::State;
    use craft_ui::patterns::form_dialogs::DialogFields;
    let image = Rect::from_min_size(Pos2::ZERO, vec2(300.0, 400.0));
    let selected = Rect::from_min_max(pos2(0.2, 0.25), pos2(0.8, 0.75));
    let sheet = |id, generation, crop: Rect| {
        PrintSheet::new(vec2(300.0, 400.0), image, egui::load::SizedTexture::new(egui::TextureId::User(id), vec2(20.0, 20.0)), "Synthetic".into())
            .crop(PrintCrop::new(crop, vec2(0.01, 0.01)).unwrap())
            .crop_source(generation)
    };
    let mut hosted = HostedPrint::new(State::default(), DialogFields::new(), Vec::new());
    hosted.set_sheet(sheet(1, 1, selected));
    let feedback = Rect::from_min_max(pos2(0.3, 0.25), selected.max);
    hosted.crops.push(feedback);
    hosted.set_sheet(sheet(1, 1, feedback));
    assert_eq!(hosted.take_crops(), vec![feedback], "same-source feedback retains pending output");
    let unavailable =
        PrintSheet::new(vec2(300.0, 400.0), image, egui::load::SizedTexture::new(egui::TextureId::User(1), vec2(20.0, 20.0)), "Synthetic".into())
            .crop_source(1);
    for replacement in [Some(sheet(2, 1, selected)), Some(sheet(1, 2, selected)), Some(unavailable), None] {
        hosted.set_sheet(sheet(1, 1, selected));
        hosted.crops.push(feedback);
        hosted.set_sheet(replacement);
        assert!(hosted.take_crops().is_empty(), "source replacement or crop removal discards old untagged rectangles");
    }
}

#[trial]
fn crop_release_without_a_paper_placement_unblocks_numeric_edits() {
    use craft_ui::testing::focus::AccessActionKind;
    let image = Rect::from_min_size(Pos2::ZERO, vec2(300.0, 400.0));
    let selected = Rect::from_min_max(pos2(0.2, 0.25), pos2(0.8, 0.75));
    let CropFixture { fixture: mut f, crop, paper, .. } = rig_with(image, selected);
    let left = f.by_label("Crop left edge").unwrap();
    f.press(&left);
    paper.set(egui::Vec2::ZERO);
    f.release(&left).settle();
    paper.set(image.size());
    f.settle();
    let bottom = f.by_label("Crop bottom edge").unwrap();
    f.access(AccessActionKind::SetValue(0.65), &bottom).settle();
    assert!((crop.get().bottom() - 0.65).abs() < 1e-6);
}

#[trial]
fn numeric_crop_request_does_not_swallow_a_simultaneous_press() {
    use craft_ui::testing::focus::{AccessActionKind, access_request_on};
    let image = Rect::from_min_size(Pos2::ZERO, vec2(300.0, 400.0));
    let selected = Rect::from_min_max(pos2(0.2, 0.25), pos2(0.8, 0.75));
    let CropFixture { fixture: mut f, crop, .. } = rig_with(image, selected);
    let origin = f.by_label("Crop left edge").unwrap().center();
    let bottom = f.by_label("Crop bottom edge").unwrap();
    f.frame(vec![
        access_request_on(AccessActionKind::SetValue(0.65), &bottom),
        egui::Event::PointerMoved(origin),
        egui::Event::PointerButton { pos: origin, button: egui::PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE },
    ])
    .settle();
    let end = origin + vec2(24.0, 0.0);
    f.frame(vec![egui::Event::PointerMoved(end)]).settle();
    f.release_at(end).settle();
    assert!((crop.get().bottom() - 0.65).abs() < 1e-6);
    assert!(crop.get().left() > selected.left());
}

#[trial]
fn perpendicular_drag_does_not_arm_rollback_and_can_still_move_later() {
    let image = Rect::from_min_size(Pos2::ZERO, vec2(300.0, 400.0));
    let selected = Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0));
    for turn in [false, true] {
        let CropFixture { fixture: mut f, crop, view_clip, .. } = rig_with(image, selected);
        let preview = f.by_label("Print preview image").unwrap().rect;
        view_clip.set(Some(Rect::from_min_max(preview.min + preview.size() * vec2(0.4, 0.3), preview.max)));
        f.settle();
        let left = f.by_label("Crop left edge").unwrap().center();
        f.drag_hold_at(left, vec2(0.0, 20.0)).settle();
        assert_eq!(crop.get(), selected);
        let changed = Rect::from_min_max(Pos2::ZERO, pos2(1.0, 0.7));
        crop.set(changed);
        if turn {
            f.frame(vec![egui::Event::PointerMoved(left + vec2(20.0, 20.0))]).settle();
            assert!(crop.get().left() > 0.0);
        }
        f.key(Key::Escape, Modifiers::NONE).settle();
        assert_eq!(crop.get(), if turn { selected } else { changed });
    }
}

#[trial]
fn replacing_a_source_rejects_old_access_targets_but_accepts_current_edits_during_a_stale_drag() {
    use craft_ui::testing::focus::AccessActionKind;
    let image = Rect::from_min_size(Pos2::ZERO, vec2(300.0, 400.0));
    let selected = Rect::from_min_max(pos2(0.2, 0.25), pos2(0.8, 0.75));
    for reuse_texture in [false, true] {
        let CropFixture { fixture: mut f, crop, source, other_picture, .. } = rig_with(image, selected);
        source.set(Some(1));
        f.settle();
        let old = f.by_label("Crop bottom edge").unwrap();
        let left = f.by_label("Crop left edge").unwrap();
        f.drag_hold_at(left.center(), vec2(12.0, 0.0)).settle();
        assert_ne!(crop.get(), selected);
        crop.set(selected);
        if reuse_texture {
            source.set(Some(2));
        } else {
            other_picture.set(true);
        }
        f.settle();
        f.access(AccessActionKind::SetValue(0.55), &old).settle();
        assert_eq!(crop.get(), selected, "the old request cannot target the new source");
        let bottom = f.by_label("Crop bottom edge").unwrap();
        f.access(AccessActionKind::SetValue(0.65), &bottom).settle();
        f.release_at(left.center() + vec2(24.0, 0.0)).settle();
        assert_eq!(crop.get(), Rect::from_min_max(selected.min, pos2(0.8, 0.65)));
    }
}

#[trial]
fn an_unheld_done_keeps_the_crop_from_its_last_pass() {
    use super::{HostedPrint, PrintFinish};
    use crate::ui::State;
    use craft_ui::dialog::{DialogHost, DialogResult};
    use craft_ui::patterns::form_dialogs::DialogFields;
    use craft_ui::testing::focus::{AccessActionKind, access_request_on};
    use std::cell::RefCell;
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let shown = host.clone();
    host.borrow_mut().open(HostedPrint::new(State::default(), DialogFields::new(), Vec::new()));
    let selected = Rect::from_min_max(pos2(0.2, 0.25), pos2(0.8, 0.75));
    let mut f = Fixture::new(move |ui| {
        let mut host = shown.borrow_mut();
        if let Some(dialog) = host.get_mut::<HostedPrint>() {
            let paper = vec2(300.0, 400.0);
            let texture = egui::load::SizedTexture::new(egui::TextureId::default(), vec2(20.0, 20.0));
            dialog.set_sheet(
                PrintSheet::new(paper, Rect::from_min_size(Pos2::ZERO, paper), texture, "Synthetic".into())
                    .crop(PrintCrop::new(selected, vec2(0.01, 0.01)).unwrap()),
            );
        }
        host.run(ui);
    });
    f.room(vec2(1200.0, 900.0)).settle();
    // The host restores this sheet in the next pass, without drawing the intervening empty sheet.
    let old = f.by_label("Crop bottom edge").unwrap();
    host.borrow_mut().get_mut::<HostedPrint>().unwrap().set_sheet(None);
    f.settle();
    f.access(AccessActionKind::SetValue(0.55), &old).settle();
    assert!(host.borrow_mut().get_mut::<HostedPrint>().unwrap().take_crops().is_empty());
    let done = f.by_label("Done").unwrap();
    f.press(&done);
    let bottom = f.by_label("Crop bottom edge").unwrap();
    f.frame(vec![
        access_request_on(AccessActionKind::SetValue(0.65), &bottom),
        egui::Event::PointerButton { pos: done.center(), button: egui::PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE },
    ])
    .settle();
    let answer = host.borrow_mut().take::<HostedPrint>().and_then(DialogResult::ok).unwrap();
    assert_eq!(answer.finish, PrintFinish::Done);
    assert_eq!(answer.pending_crop, Some(Rect::from_min_max(selected.min, pos2(0.8, 0.65))));
}

#[trial]
fn held_done_keeps_a_crop_accepted_in_the_closing_pass() {
    use super::PrintFinish;
    use craft_ui::dialog::DialogResult;
    use craft_ui::testing::focus::{AccessActionKind, access_request_on};

    let (mut f, host) = held_crop_dialog();
    let done = f.by_label("Done").unwrap();
    f.click(&done).settle();
    let bottom = f.by_label("Crop bottom edge").unwrap();
    {
        let mut host = host.borrow_mut();
        let dialog = host.get_mut::<super::HostedPrint>().unwrap();
        let filed = dialog.take_ok().unwrap();
        assert_eq!(filed.finish, PrintFinish::Done);
        assert!(filed.pending_crop.is_none(), "filing an answer does not take the live queue");
        assert!(dialog.take_crops().is_empty());
        dialog.answer_ok(Ok(()));
    }
    f.frame(vec![access_request_on(AccessActionKind::SetValue(0.65), &bottom)]).settle();
    let answer = host.borrow_mut().take::<super::HostedPrint>().and_then(DialogResult::ok).unwrap();
    assert_eq!(answer.finish, PrintFinish::Done);
    assert_eq!(answer.pending_crop, Some(Rect::from_min_max(pos2(0.2, 0.25), pos2(0.8, 0.65))));
}

#[trial]
fn held_confirm_returns_only_the_latest_undrained_crop_from_the_current_source() {
    use super::{HostedPrint, PrintFinish};
    use craft_ui::dialog::DialogResult;
    use craft_ui::testing::focus::AccessActionKind;

    for case in ["undrained", "drained", "replaced"] {
        let (mut f, host) = held_crop_dialog();
        let done = f.by_label("Done").unwrap();
        f.click(&done).settle();
        let bottom = f.by_label("Crop bottom edge").unwrap();
        f.access(AccessActionKind::SetValue(0.6), &bottom).settle();
        let bottom = f.by_label("Crop bottom edge").unwrap();
        f.access(AccessActionKind::SetValue(0.65), &bottom).settle();
        let mut host = host.borrow_mut();
        let dialog = host.get_mut::<HostedPrint>().unwrap();
        assert!(dialog.take_ok().is_some());
        let expected = Rect::from_min_max(pos2(0.2, 0.25), pos2(0.8, 0.65));
        if case == "drained" {
            assert_eq!(dialog.take_crops().last().copied(), Some(expected));
        } else if case == "replaced" {
            dialog.set_sheet(held_crop_sheet(2));
        }
        dialog.answer_ok(Ok(()));
        assert!(host.confirm::<HostedPrint>(f.ctx()));
        let answer = host.take::<HostedPrint>().and_then(DialogResult::ok).unwrap();
        assert_eq!(answer.finish, PrintFinish::Done);
        assert_eq!(answer.pending_crop, (case == "undrained").then_some(expected), "{case}");
    }
}

fn held_crop_sheet(source: u64) -> PrintSheet {
    let paper = vec2(300.0, 400.0);
    let texture = egui::load::SizedTexture::new(egui::TextureId::default(), vec2(20.0, 20.0));
    let selected = Rect::from_min_max(pos2(0.2, 0.25), pos2(0.8, 0.75));
    PrintSheet::new(paper, Rect::from_min_size(Pos2::ZERO, paper), texture, "Synthetic".into())
        .crop(PrintCrop::new(selected, vec2(0.01, 0.01)).unwrap())
        .crop_source(source)
}

fn held_crop_dialog() -> (Fixture, Rc<std::cell::RefCell<craft_ui::dialog::DialogHost>>) {
    use super::HostedPrint;
    use crate::ui::State;
    use craft_ui::dialog::DialogHost;
    use craft_ui::patterns::form_dialogs::DialogFields;
    use std::cell::RefCell;

    let host = Rc::new(RefCell::new(DialogHost::new()));
    let mut dialog = HostedPrint::new(State::default(), DialogFields::new(), Vec::new()).held_ok();
    dialog.set_sheet(held_crop_sheet(1));
    host.borrow_mut().open(dialog);
    let shown = host.clone();
    let mut f = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    f.room(vec2(1200.0, 900.0)).settle();
    (f, host)
}
