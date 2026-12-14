//! Opt-in print crop markers; synthetic pictures only, no printer discovery or jobs.
use craft_print::ui::{PrintCrop, PrintDialog, PrintSheet, Printer, Settings};
use craft_ui::contract::Bind;
use craft_ui::patterns::form_dialogs::DialogFields;
use craft_ui::primitives::TextureCache;
use craft_ui::testing::{Fixture, trial};
use egui::{Color32, ColorImage, Key, Modifiers, Pos2, Rect, Shape, Vec2, pos2, vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const IMAGE: Rect = Rect::from_min_max(Pos2::new(40.0, 60.0), Pos2::new(240.0, 260.0));
fn initial() -> Rect {
    Rect::from_min_max(pos2(0.2, 0.25), pos2(0.8, 0.75))
}
struct CropFixture {
    fixture: Fixture,
    crop: Rc<Cell<Rect>>,
    updates: Rc<RefCell<Vec<Rect>>>,
    moves: Rc<Cell<usize>>,
    texture: Rc<Cell<Option<egui::TextureId>>>,
    view_clip: Rc<Cell<Option<Rect>>>,
}

fn rig(enabled: bool) -> CropFixture {
    rig_with(enabled, IMAGE, initial(), None)
}

fn rig_with(enabled: bool, image: Rect, selected: Rect, paper_color: Option<Color32>) -> CropFixture {
    let crop = Rc::new(Cell::new(selected));
    let current = crop.clone();
    let updates = Rc::new(RefCell::new(Vec::new()));
    let seen = updates.clone();
    let moves = Rc::new(Cell::new(0));
    let moved = moves.clone();
    let texture = Rc::new(Cell::new(None));
    let tex = texture.clone();
    let view_clip = Rc::new(Cell::new(None::<Rect>));
    let clipped = view_clip.clone();
    let mut settings = Settings::default();
    let mut fields = DialogFields::new();
    let printers = vec![Printer::new("Synthetic")];
    let mut fixture = Fixture::new(move |ui| {
        let id = TextureCache::texture(ui.ctx(), "crop-fixture", || ColorImage::filled([20, 20], Color32::from_rgb(80, 140, 200)));
        tex.set(Some(id));
        let mut sheet = PrintSheet::new(vec2(300.0, 400.0), image, egui::load::SizedTexture::new(id, vec2(20.0, 20.0)), "Synthetic".into());
        if let Some(color) = paper_color {
            sheet = sheet.paper_color(color);
        }
        if enabled {
            sheet = sheet.crop(PrintCrop::new(current.get(), vec2(1.0 / 600.0, 1.0 / 400.0)).unwrap());
        }
        let outer_clip = ui.clip_rect();
        if let Some(clip) = clipped.get() {
            ui.set_clip_rect(outer_clip.intersect(clip));
        }
        let out = PrintDialog::new(Bind::bound(&mut settings), &printers, Bind::bound(&mut fields)).sheet(&sheet).ready(true).show(ui);
        ui.set_clip_rect(outer_clip);
        moved.set(moved.get() + out.moved.len());
        for rect in out.cropped {
            current.set(rect);
            seen.borrow_mut().push(rect);
        }
    });
    fixture.room(vec2(1200.0, 900.0)).settle();
    CropFixture { fixture, crop, updates, moves, texture, view_clip }
}

#[trial]
fn default_sheet_has_no_crop_parts_and_still_moves_the_image() {
    let CropFixture { fixture: mut f, updates: crops, moves, .. } = rig(false);
    for name in ["Crop left edge", "Crop right edge", "Crop top edge", "Crop bottom edge"] {
        assert!(f.by_label(name).is_none());
    }
    let image = f.by_label("Image box").unwrap();
    f.drag(&image, vec2(20.0, 10.0)).settle();
    assert!(moves.get() > 0);
    assert!(crops.borrow().is_empty());
}

#[trial]
fn markers_crop_without_moving_the_image_and_clamp_before_crossing() {
    let CropFixture { fixture: mut f, crop, updates, moves, .. } = rig(true);
    let left = f.by_label("Crop left edge").expect("opt-in crop declares the left marker");
    let right = f.by_label("Crop right edge").unwrap();
    let top = f.by_label("Crop top edge").unwrap();
    let bottom = f.by_label("Crop bottom edge").unwrap();
    assert!((left.center().y - right.center().y).abs() < 0.01);
    assert!((top.center().x - bottom.center().x).abs() < 0.01);
    let image = f.by_label("Image box").unwrap();
    let before = crop.get();
    f.drag(&left, vec2(image.rect.width() * 0.1, 0.0)).settle();
    assert!(crop.get().left() > before.left());
    assert_eq!(crop.get().right(), before.right());
    assert_eq!(crop.get().min.y, before.min.y);
    assert_eq!(crop.get().max.y, before.max.y);
    assert_eq!(moves.get(), 0);
    assert!(!updates.borrow().is_empty());
    let left = f.by_label("Crop left edge").unwrap();
    f.drag(&left, vec2(image.rect.width() * 2.0, 0.0)).settle();
    assert!(crop.get().width() > 0.0 && crop.get().width() <= 1.0 / 600.0 + 1e-6);
    assert_eq!(moves.get(), 0);
    let top = f.by_label("Crop top edge").unwrap();
    f.drag(&top, vec2(0.0, -image.rect.height() * 2.0)).settle();
    assert_eq!(crop.get().top(), 0.0);
}

#[trial]
fn crop_clips_texture_uvs_and_dims_paper_outside_the_area() {
    let CropFixture { fixture: mut f, texture, .. } = rig(true);
    f.settle();
    let shapes = f.frame_shapes();
    let id = texture.get().unwrap();
    let image = shapes
        .iter()
        .find_map(|s| match s {
            Shape::Mesh(m) if m.texture_id == id => Some(m),
            _ => None,
        })
        .unwrap();
    let mut uv = Rect::NOTHING;
    for vertex in &image.vertices {
        uv.extend_with(vertex.uv);
    }
    assert!((uv.min - initial().min).length() < 1e-5 && (uv.max - initial().max).length() < 1e-5);
    assert!(
        shapes.iter().any(|shape| matches!(shape, Shape::Rect(rect) if rect.fill == Color32::WHITE
        && (rect.rect.min - image.calc_bounds().min).length() < 0.05
        && (rect.rect.max - image.calc_bounds().max).length() < 0.05)),
        "only the cropped image area stays paper-white"
    );
    assert!(
        shapes.iter().any(|s| matches!(s,Shape::Rect(r) if r.fill!=Color32::WHITE && r.rect.contains(image.calc_bounds().center()))),
        "the paper is dimmed behind the clipped bright area"
    );
    let triangles = shapes.iter().filter(|s| matches!(s,Shape::Mesh(m) if m.texture_id!=id && m.vertices.len()==3)).count();
    assert!(triangles >= 4, "four triangular markers are painted");
}

#[trial]
fn cancelling_a_crop_drag_restores_the_opening_rectangle() {
    let CropFixture { fixture: mut f, crop, moves, .. } = rig(true);
    let before = crop.get();
    let left = f.by_label("Crop left edge").unwrap();
    let image = f.by_label("Image box").unwrap();
    f.drag_hold_at(left.center(), vec2(image.rect.width() * 0.1, 0.0)).settle();
    assert_ne!(crop.get(), before);
    f.key(Key::Escape, Modifiers::NONE).settle();
    assert_eq!(crop.get(), before);
    assert_eq!(moves.get(), 0);
}

#[trial]
fn invalid_crop_geometry_is_refused_before_creating_parts() {
    for rect in [
        Rect::NOTHING,
        Rect::from_min_max(pos2(-0.1, 0.0), pos2(0.5, 0.5)),
        Rect::from_min_max(pos2(0.1, 0.1), pos2(f32::NAN, 0.5)),
        Rect::from_min_max(pos2(0.0, 0.0), pos2(1.1, 1.0)),
    ] {
        assert!(PrintCrop::new(rect, Vec2::splat(0.01)).is_none());
    }
    assert!(PrintCrop::new(initial(), Vec2::ZERO).is_none());
}

#[trial]
fn full_paper_left_and_top_triangles_each_have_a_real_selectable_region() {
    for selected in [Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)), Rect::from_min_max(Pos2::ZERO, pos2(0.8, 0.75))] {
        for left_edge in [true, false] {
            let paper = Rect::from_min_size(Pos2::ZERO, vec2(300.0, 400.0));
            let CropFixture { fixture: mut f, crop, moves, .. } = rig_with(true, paper, selected, None);
            let original_max = selected.max;
            let left = f.by_label("Crop left edge").unwrap();
            let top = f.by_label("Crop top edge").unwrap();
            let half = left.rect.width() / 2.0;
            let image = f.by_label("Image box").unwrap();
            // These visible portions belong to different triangles even when their bounds coincide.
            let (at, by) = if left_edge {
                (left.center() + vec2(half * 0.5, -half * 0.75), vec2(image.rect.width() * 0.1, 0.0))
            } else {
                (top.center() + vec2(-half * 0.75, half * 0.5), vec2(0.0, image.rect.height() * 0.1))
            };
            f.drag_at(at, by).settle();
            let selected = crop.get();
            if left_edge {
                assert!(selected.left() > 0.0);
                assert_eq!(selected.top(), 0.0);
            } else {
                assert!(selected.top() > 0.0);
                assert_eq!(selected.left(), 0.0);
            }
            assert_eq!(selected.max, original_max);
            assert_eq!(moves.get(), 0);
        }
    }
}

#[trial]
fn a_completed_crop_cannot_be_undone_by_a_later_unmoved_press_escape() {
    let CropFixture { fixture: mut f, crop, updates, .. } = rig(true);
    let left = f.by_label("Crop left edge").unwrap();
    let image = f.by_label("Image box").unwrap();
    f.drag(&left, vec2(image.rect.width() * 0.1, 0.0)).settle();
    let committed = crop.get();
    assert_ne!(committed, initial());
    for click_release in [false, true] {
        let top = f.by_label("Crop top edge").unwrap();
        if click_release {
            f.press(&top).release(&top).settle();
        }
        let count = updates.borrow().len();
        f.press(&top).key(Key::Escape, Modifiers::NONE).settle();
        assert_eq!(crop.get(), committed);
        assert_eq!(updates.borrow().len(), count, "an unmoved new press has no opening crop to roll back");
        f.release(&top).settle();
    }
    let top = f.by_label("Crop top edge").unwrap();
    f.drag_hold_at(top.center(), vec2(0.0, image.rect.height() * 0.1)).settle();
    assert_ne!(crop.get(), committed);
    f.key(Key::Escape, Modifiers::NONE).settle();
    assert_eq!(crop.get(), committed, "a genuinely running new drag still restores its own origin");
}

fn texture_bounds(f: &mut Fixture, texture: egui::TextureId) -> Rect {
    f.frame_shapes()
        .iter()
        .find_map(|shape| match shape {
            Shape::Mesh(mesh) if mesh.texture_id == texture => Some(mesh.calc_bounds()),
            _ => None,
        })
        .expect("the cropped synthetic texture is painted")
}

fn bright_area(f: &mut Fixture, color: Color32, image: Rect) -> Rect {
    f.frame_shapes()
        .iter()
        .find_map(|shape| match shape {
            // The preview well can share the paper color. Its extent is not the cropped texture's.
            Shape::Rect(rect) if rect.fill == color && rect.rect.contains(image.center()) && (rect.rect.size() - image.size()).length() < 0.05 => {
                Some(rect.rect)
            }
            _ => None,
        })
        .expect("the selected area retains the requested paper color")
}

fn painted_marker(f: &mut Fixture, texture: egui::TextureId, expected: Rect) -> Rect {
    f.frame_shapes()
        .iter()
        .find_map(|shape| match shape {
            Shape::Mesh(mesh)
                if mesh.texture_id != texture
                    && mesh.vertices.len() == 3
                    && (mesh.calc_bounds().min - expected.min).length() < 0.05
                    && (mesh.calc_bounds().max - expected.max).length() < 0.05 =>
            {
                Some(mesh.calc_bounds())
            }
            _ => None,
        })
        .expect("the crop triangle is painted at its expected displayed position")
}

#[trial]
fn proposed_image_position_moves_crop_shading_and_markers_before_host_feedback() {
    // The fixture deliberately never writes back out.moved, preserving the actual proposed-value path.
    for color in [Color32::WHITE, Color32::BLACK] {
        let CropFixture { fixture: mut f, moves, texture, .. } = rig_with(true, IMAGE, initial(), Some(color));
        let texture = texture.get().unwrap();
        let before = texture_bounds(&mut f, texture);
        assert_eq!(bright_area(&mut f, color, before), before);
        let markers = ["Crop left edge", "Crop right edge", "Crop top edge", "Crop bottom edge"].map(|name| f.by_label(name).unwrap().rect);
        for expected in markers {
            painted_marker(&mut f, texture, expected);
        }
        let image = f.by_label("Image box").unwrap();
        let by = vec2(12.0, 10.0);
        f.drag_hold_at(image.center(), by);
        assert!(moves.get() > 0);
        let moved = texture_bounds(&mut f, texture);
        assert!((moved.min - before.min - by).length() < 0.05);
        assert!((bright_area(&mut f, color, moved).min - moved.min).length() < 0.05);
        assert!((bright_area(&mut f, color, moved).max - moved.max).length() < 0.05);
        for (index, before) in markers.into_iter().enumerate() {
            let delta = if index < 2 { vec2(by.x, 0.0) } else { vec2(0.0, by.y) };
            painted_marker(&mut f, texture, before.translate(delta));
        }
        f.release_at(image.center() + by).settle();
    }
}

#[trial]
fn every_overlapping_horizontal_vertical_marker_pair_has_distinct_pointer_targets() {
    for horizontal in [0, 1] {
        for vertical in [2, 3] {
            for move_horizontal in [true, false] {
                // Each selected pair meets exactly at the physical paper's top-left corner.
                // In particular right/top is the reported image(-225,0)..(75,400), crop(.25,0)..(.75,.75).
                let x = if horizontal == 0 { -75.0 } else { -225.0 };
                let y = if vertical == 2 { 0.0 } else { -300.0 };
                let original = Rect::from_min_max(pos2(0.25, if vertical == 2 { 0.0 } else { 0.25 }), pos2(0.75, 0.75));
                let image = Rect::from_min_size(pos2(x, y), vec2(300.0, 400.0));
                let CropFixture { fixture: mut f, crop, moves, .. } = rig_with(true, image, original, None);
                let horizontal_label = if horizontal == 0 { "Crop left edge" } else { "Crop right edge" };
                let vertical_label = if vertical == 2 { "Crop top edge" } else { "Crop bottom edge" };
                let horizontal_target = f.by_label(horizontal_label).unwrap();
                let vertical_target = f.by_label(vertical_label).unwrap();
                assert!((horizontal_target.center() - vertical_target.center()).length() < 0.05, "the measured pair really overlaps");
                let half = horizontal_target.rect.width() / 2.0;
                let (at, delta) = if move_horizontal {
                    (horizontal_target.center() + vec2(half * 0.5, -half * 0.75), vec2(if horizontal == 0 { 10.0 } else { -10.0 }, 0.0))
                } else {
                    (vertical_target.center() + vec2(-half * 0.75, half * 0.5), vec2(0.0, if vertical == 2 { 10.0 } else { -10.0 }))
                };
                f.drag_at(at, delta).settle();
                let changed = crop.get();
                if move_horizontal {
                    assert_eq!((changed.top(), changed.bottom()), (original.top(), original.bottom()));
                    if horizontal == 0 {
                        assert!(changed.left() > original.left());
                        assert_eq!(changed.right(), original.right());
                    } else {
                        assert!(changed.right() < original.right());
                        assert_eq!(changed.left(), original.left());
                    }
                } else {
                    assert_eq!((changed.left(), changed.right()), (original.left(), original.right()));
                    if vertical == 2 {
                        assert!(changed.top() > original.top());
                        assert_eq!(changed.bottom(), original.bottom());
                    } else {
                        assert!(changed.bottom() < original.bottom());
                        assert_eq!(changed.top(), original.top());
                    }
                }
                assert_eq!(moves.get(), 0, "the real pointer edits only its selected crop edge");
            }
        }
    }
}

const CROP_LABELS: [&str; 4] = ["Crop left edge", "Crop right edge", "Crop top edge", "Crop bottom edge"];

#[trial]
fn overhanging_image_keeps_all_four_crop_edges_visible_draggable_and_exact() {
    let overhang = Rect::from_min_max(pos2(-300.0, -400.0), pos2(600.0, 800.0));
    let full = Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0));
    for room in [vec2(1000.0, 850.0), vec2(1400.0, 1050.0)] {
        for (edge, label) in CROP_LABELS.into_iter().enumerate() {
            let CropFixture { fixture: mut f, crop, moves, texture, .. } = rig_with(true, overhang, full, None);
            f.room(room).settle();
            let preview = f.by_label("Print preview image").unwrap().rect;
            let texture = texture.get().unwrap();
            let before = texture_bounds(&mut f, texture);
            let scale = before.width() / 300.0; // The full overhang covers the physical paper.
            let targets = CROP_LABELS.map(|name| f.by_label(name).unwrap());
            for target in &targets {
                assert!(preview.contains_rect(target.rect), "the entire marker stays in the preview");
                painted_marker(&mut f, texture, target.rect);
            }
            let target = f.by_label(label).unwrap();
            let delta = if edge < 2 { vec2(if edge == 0 { 12.0 } else { -12.0 }, 0.0) } else { vec2(0.0, if edge == 2 { 12.0 } else { -12.0 }) };
            f.drag(&target, delta).settle();
            let mut expected = full;
            match edge {
                0 => expected.min.x += delta.x / (overhang.width() * scale),
                1 => expected.max.x += delta.x / (overhang.width() * scale),
                2 => expected.min.y += delta.y / (overhang.height() * scale),
                _ => expected.max.y += delta.y / (overhang.height() * scale),
            }
            assert!(
                (crop.get().min - expected.min).length() < 1e-5 && (crop.get().max - expected.max).length() < 1e-5,
                "edge {edge} travels from its original normalized value without jumping to the visible ruler: {:?} != {expected:?}",
                crop.get()
            );
            assert_eq!(moves.get(), 0);
            assert_eq!(texture_bounds(&mut f, texture), before, "this small crop remains beyond the paper; print placement is unchanged");
        }
    }
}

#[trial]
fn same_boundary_offscreen_edges_have_distinct_hits_and_cancel_their_own_drag() {
    let full = Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0));
    let outside = Rect::from_min_max(pos2(600.0, 800.0), pos2(1200.0, 1600.0));
    for (edge, label) in CROP_LABELS.into_iter().enumerate() {
        let CropFixture { fixture: mut f, crop, moves, .. } = rig_with(true, outside, full, None);
        let preview = f.by_label("Print preview image").unwrap().rect;
        let targets = CROP_LABELS.map(|name| f.by_label(name).unwrap());
        for target in &targets {
            assert!(preview.contains_rect(target.rect));
        }
        assert!(!targets[0].rect.intersect(targets[1].rect).is_positive());
        assert!(!targets[2].rect.intersect(targets[3].rect).is_positive());
        let target = f.by_label(label).unwrap();
        let delta = if edge < 2 { vec2(if edge == 0 { 10.0 } else { -10.0 }, 0.0) } else { vec2(0.0, if edge == 2 { 10.0 } else { -10.0 }) };
        f.drag_hold_at(target.center(), delta).settle();
        assert_ne!(crop.get(), full, "edge {edge} is actually reachable");
        assert_eq!(moves.get(), 0);
        f.key(Key::Escape, Modifiers::NONE).settle();
        assert_eq!(crop.get(), full);
        f.release_at(target.center() + delta).settle();
        let target = f.by_label(label).unwrap();
        f.drag(&target, delta).settle();
        let committed = crop.get();
        assert_ne!(committed, full);
        let target = f.by_label(label).unwrap();
        f.press(&target).key(Key::Escape, Modifiers::NONE).settle();
        assert_eq!(crop.get(), committed, "the completed displaced crop has no stale rollback");
    }
}

#[trial]
fn ordinary_in_view_markers_keep_their_absolute_geometry_and_mapping() {
    let CropFixture { fixture: mut f, crop, texture, .. } = rig(true);
    let texture = texture.get().unwrap();
    let selected = texture_bounds(&mut f, texture);
    let image = f.by_label("Image box").unwrap().rect;
    let left = f.by_label(CROP_LABELS[0]).unwrap();
    let right = f.by_label(CROP_LABELS[1]).unwrap();
    let top = f.by_label(CROP_LABELS[2]).unwrap();
    let bottom = f.by_label(CROP_LABELS[3]).unwrap();
    assert!((left.center().x - selected.left()).abs() < 0.05);
    assert!((right.center().x - selected.right()).abs() < 0.05);
    assert!((top.center().y - selected.top()).abs() < 0.05);
    assert!((bottom.center().y - selected.bottom()).abs() < 0.05);
    let by = vec2(image.width() * 0.1, 0.0);
    f.drag(&left, by).settle();
    assert!((crop.get().left() - initial().left() - 0.1).abs() < 1e-5);
    assert_eq!(crop.get().max, initial().max);
    assert_eq!(crop.get().top(), initial().top());
}

// Failure-only diagnostics keep the requested outer clip distinct from the modal's actual paint clip.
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
        let CropFixture { fixture: mut f, crop, moves, texture, view_clip, .. } = rig_with(true, overhang, full, None);
        let preview = f.by_label("Print preview image").unwrap().rect;
        let clip = Rect::from_min_max(preview.min + preview.size() * vec2(0.3, 0.25), preview.max - preview.size() * vec2(0.2, 0.2));
        view_clip.set(Some(clip));
        let painted = f.frame_clipped_shapes();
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
        let CropFixture { fixture: mut f, crop, moves, texture, view_clip, .. } = rig_with(true, paper, full, None);
        let original = f.by_label("Crop left edge").unwrap().center();
        let clip = Rect::from_min_size(original - vec2(4.375, 4.625), vec2(38.125, 14.375));
        view_clip.set(Some(clip));
        let painted = f.frame_clipped_shapes();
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
fn coincident_same_axis_edges_get_distinct_proxies_and_keep_relative_drag_mapping() {
    let next = f32::from_bits(0.5_f32.to_bits() + 1);
    for edge in 0..4 {
        let horizontal = edge < 2;
        let initial =
            if horizontal { Rect::from_min_max(pos2(0.5, 0.25), pos2(next, 0.75)) } else { Rect::from_min_max(pos2(0.25, 0.5), pos2(0.75, next)) };
        let CropFixture { fixture: mut f, crop, moves, .. } = rig_with(true, IMAGE, initial, None);
        let image = f.by_label("Image box").unwrap().rect;
        let first = if horizontal { 0 } else { 2 };
        let a = image.min + image.size() * initial.min.to_vec2();
        let b = image.min + image.size() * initial.max.to_vec2();
        assert_eq!(if horizontal { a.x } else { a.y }, if horizontal { b.x } else { b.y }, "fixture must exercise screen-coordinate collapse");
        let before = f.by_label(CROP_LABELS[first]).unwrap();
        let after = f.by_label(CROP_LABELS[first + 1]).unwrap();
        assert_ne!(before.center(), after.center(), "both same-axis edges need their own press location");
        let target = f.by_label(CROP_LABELS[edge]).unwrap();
        let by = if horizontal { vec2(if edge == 0 { -12.0 } else { 12.0 }, 0.0) } else { vec2(0.0, if edge == 2 { -12.0 } else { 12.0 }) };
        f.drag_hold_at(target.center(), by).settle();
        let changed = crop.get();
        let mut expected = initial;
        match edge {
            0 => expected.min.x += by.x / image.width(),
            1 => expected.max.x += by.x / image.width(),
            2 => expected.min.y += by.y / image.height(),
            _ => expected.max.y += by.y / image.height(),
        }
        assert!(
            (changed.min - expected.min).length() < 1e-5 && (changed.max - expected.max).length() < 1e-5,
            "edge {edge}: {changed:?} != {expected:?}"
        );
        assert_eq!(moves.get(), 0);
        f.key(Key::Escape, Modifiers::NONE).settle();
        assert_eq!(crop.get(), initial, "edge {edge}: Cancel restores the narrow crop");
    }
}

#[trial]
fn enlarged_pointer_targets_keep_crossing_triangles_separate_and_rectangles_expanded() {
    use craft_theme::{AppSizes, SizeValue};
    use craft_ui::runtime::env::RootEnv;
    use std::sync::Arc;

    for horizontal in [true, false] {
        let full = Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0));
        let paper = Rect::from_min_size(Pos2::ZERO, vec2(300.0, 400.0));
        let CropFixture { fixture: mut f, crop, moves, .. } = rig_with(true, paper, full, None);
        let mut sizes = AppSizes::default();
        sizes.all.insert("size.hit.target".to_owned(), SizeValue::Number(32.0));
        let mut root = RootEnv::default();
        root.sizes = Arc::new(sizes);
        f.root(root).settle();
        let left = f.by_label(CROP_LABELS[0]).unwrap();
        let top = f.by_label(CROP_LABELS[2]).unwrap();
        assert_eq!(left.center(), top.center());
        let half = left.rect.width() / 2.0;
        assert!(half * 2.0 < 32.0, "fixture must require target expansion without exact hits");
        let at = left.center() + if horizontal { vec2(half * 0.5, -half * 0.75) } else { vec2(-half * 0.75, half * 0.5) };
        let by = if horizontal { vec2(12.0, 0.0) } else { vec2(0.0, 12.0) };
        f.drag_hold_at(at, by).settle();
        if horizontal {
            assert!(crop.get().left() > full.left());
            assert_eq!((crop.get().top(), crop.get().bottom()), (full.top(), full.bottom()));
        } else {
            assert!(crop.get().top() > full.top());
            assert_eq!((crop.get().left(), crop.get().right()), (full.left(), full.right()));
        }
        assert_eq!(moves.get(), 0);
        f.key(Key::Escape, Modifiers::NONE).settle();
        assert_eq!(crop.get(), full);
    }

    let CropFixture { fixture: mut f, crop, .. } = rig(true);
    let mut sizes = AppSizes::default();
    sizes.all.insert("size.hit.target".to_owned(), SizeValue::Number(32.0));
    let mut root = RootEnv::default();
    root.sizes = Arc::new(sizes);
    f.root(root).settle();
    let left = f.by_label(CROP_LABELS[0]).unwrap();
    let at = pos2(left.center().x, left.rect.bottom() + 2.0);
    assert!(!left.rect.contains(at));
    f.drag_hold_at(at, vec2(12.0, 0.0)).settle();
    assert!(crop.get().left() > initial().left(), "noncrossing rectangle retains its expanded pointer target");
    f.key(Key::Escape, Modifiers::NONE).settle();
    assert_eq!(crop.get(), initial());
}
