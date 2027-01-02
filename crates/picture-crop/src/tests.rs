use crate::{
    ASPECT_RATIOS, AspectRatio, CropDragSession, CropTarget, DragMods, HandleLayout, HandlePos, MAX_OUTLINE_SEGMENTS, MAX_SIDE, MIN_CROP,
    PictureCropState, Pt2, Rect2, crop_window_padded, from_local, hit_test, screen_crop, shape_outline, to_local,
};

fn approx(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-6
}

fn approx_rect(a: Rect2, b: Rect2) -> bool {
    approx(a.x, b.x) && approx(a.y, b.y) && approx(a.w, b.w) && approx(a.h, b.h)
}

#[test]
fn headshot_workflow_4_3_to_1_1_pan_and_zoom_under_fixed_circle() {
    // 4:3 photo (400 x 300 pt) at (100, 100)
    let start = PictureCropState::new(Rect2::new(100.0, 100.0, 400.0, 300.0), [0.0; 4], false, false);
    assert_eq!(ASPECT_RATIOS.len(), 11);
    let one_by_one = AspectRatio::parse("1:1").unwrap();
    assert!(approx(one_by_one, 1.0));

    // Step 1: Crop to 1:1 -> centered 300 x 300 frame, left & right cropped by 50 pt (0.125 each)
    let squared = start.cropped_to_aspect_ratio(one_by_one).unwrap();
    assert!(approx_rect(squared.frame, Rect2::new(150.0, 100.0, 300.0, 300.0)));
    assert!(approx(squared.crop[0], 0.125) && approx(squared.crop[2], 0.125));
    assert!(approx(squared.crop[1], 0.0) && approx(squared.crop[3], 0.0));
    assert!(approx_rect(squared.source_rect(), Rect2::new(100.0, 100.0, 400.0, 300.0)));

    // Step 2: Pan photo 30 pt right inside the fixed 300 x 300 circle frame
    let pan = CropDragSession::begin(squared, CropTarget::PanImage, Pt2::new(300.0, 250.0));
    assert!(!pan.frame_changed());
    let panned = pan.update(Pt2::new(330.0, 250.0), DragMods::default());
    assert!(approx_rect(panned.frame, squared.frame));
    // Moving source right reveals more on the left (left crop shrinks by 30/400 = 0.075)
    assert!(approx(panned.crop[0], 0.05) && approx(panned.crop[2], 0.20));

    // Step 3: Zoom photo larger via white SE image handle while frame stays fixed and aspect stays 4:3
    let se_img = HandlePos::SE.point_on(panned.source_rect());
    let zoom = CropDragSession::begin(panned, CropTarget::ImageHandle(HandlePos::SE), se_img);
    assert!(!zoom.frame_changed());
    let zoomed = zoom.update(Pt2::new(se_img.x + 100.0, se_img.y + 40.0), DragMods::default());
    assert!(approx_rect(zoomed.frame, panned.frame));
    let zoomed_src = zoomed.source_rect();
    // Source width grew by 100 -> 500, aspect locked 4:3 -> height = 375
    assert!(approx(zoomed_src.w / zoomed_src.h, 4.0 / 3.0));
    assert!(approx(zoomed_src.w, 500.0) && approx(zoomed_src.h, 375.0));
}

#[test]
fn black_frame_handle_shift_keeps_square_and_outward_drag_adds_padding() {
    let sq = PictureCropState::new(Rect2::new(150.0, 100.0, 300.0, 300.0), [0.125, 0.0, 0.125, 0.0], false, false);
    let se = HandlePos::SE.point_on(sq.frame);
    let drag = CropDragSession::begin(sq, CropTarget::FrameHandle(HandlePos::SE), se);
    assert!(drag.frame_changed());
    let shrunk = drag.update(Pt2::new(se.x - 100.0, se.y - 20.0), DragMods { shift: true, alt: false });
    assert!(approx(shrunk.frame.w, shrunk.frame.h));

    // Dragging outward past source top/bottom adds negative padding
    let n = HandlePos::N.point_on(sq.frame);
    let pad_drag = CropDragSession::begin(sq, CropTarget::FrameHandle(HandlePos::N), n);
    let padded = pad_drag.update(Pt2::new(n.x, n.y - 60.0), DragMods::default());
    assert!(padded.crop[1] < 0.0 && padded.crop[1] >= MIN_CROP);
    assert!(approx(padded.frame.h, 360.0));
}

#[test]
fn fill_and_fit_preserve_frame_and_natural_aspect() {
    let box_state = PictureCropState::new(Rect2::new(10.0, 20.0, 200.0, 200.0), [0.0; 4], false, false);
    // 2:1 landscape photo inside 1:1 box
    let filled = box_state.fill(2.0).unwrap();
    assert!(approx_rect(filled.frame, box_state.frame));
    assert!(approx(filled.crop[0], 0.25) && approx(filled.crop[2], 0.25));
    assert!(approx(filled.crop[1], 0.0) && approx(filled.crop[3], 0.0));

    let fitted = box_state.fit(2.0).unwrap();
    assert!(approx_rect(fitted.frame, box_state.frame));
    assert!(approx(fitted.crop[0], 0.0) && approx(fitted.crop[2], 0.0));
    assert!(approx(fitted.crop[1], -0.5) && approx(fitted.crop[3], -0.5));
    let win = crop_window_padded(fitted.crop);
    assert!(approx(win[1], -0.5) && approx(win[3], 2.0));
}

#[test]
fn coincident_handles_offset_outward_and_frame_wins_hit_priority() {
    let uncropped = PictureCropState::new(Rect2::new(50.0, 50.0, 200.0, 100.0), [0.0; 4], false, false);
    let layout = HandleLayout::compute(&uncropped, 6.0, 14.0);
    let f_se = layout.frame.iter().find(|(h, _)| *h == HandlePos::SE).unwrap().1;
    let i_se = layout.image.iter().find(|(h, _)| *h == HandlePos::SE).unwrap().1;
    assert!(f_se.dist(i_se) >= 13.9);
    assert_eq!(hit_test(&uncropped, f_se, 8.0, 6.0, 14.0), Some(CropTarget::FrameHandle(HandlePos::SE)));
    assert_eq!(hit_test(&uncropped, i_se, 8.0, 6.0, 14.0), Some(CropTarget::ImageHandle(HandlePos::SE)));
    assert_eq!(hit_test(&uncropped, Pt2::new(150.0, 100.0), 8.0, 6.0, 14.0), Some(CropTarget::PanImage));
}

#[test]
fn flips_and_rotation_round_trip() {
    let crop = [0.1, 0.2, 0.3, 0.05];
    assert_eq!(screen_crop(screen_crop(crop, true, true), true, true), crop);

    let state = PictureCropState::new(Rect2::new(100.0, 100.0, 200.0, 100.0), crop, true, false);
    let sc = state.screen_crop();
    assert!(approx(sc[0], 0.3) && approx(sc[2], 0.1));

    let c = Pt2::new(200.0, 150.0);
    let p = Pt2::new(260.0, 180.0);
    let back = from_local(to_local(p, c, 37.5), c, 37.5);
    assert!(p.dist(back) < 1e-9);
}

#[test]
fn shape_outlines_and_hostile_inputs_are_safe() {
    let r = Rect2::new(10.0, 20.0, 100.0, 80.0);
    assert_eq!(shape_outline("ellipse", r, 48).len(), 48);
    assert_eq!(shape_outline("star", r, 24).len(), 10);
    assert_eq!(shape_outline("heart", r, 32).len(), 32);
    assert_eq!(shape_outline("diamond", r, 12).len(), 4);

    let bad = PictureCropState::new(Rect2::new(0.0, 0.0, 0.0, 100.0), [f64::NAN, 2.0, -50.0, 0.99], false, false);
    assert!(bad.crop.iter().all(|v| v.is_finite() && *v >= MIN_CROP && *v <= MAX_SIDE));
    assert!(bad.cropped_to_aspect_ratio(1.0).is_none());
    let empty_window = PictureCropState { frame: r, crop: [0.5, 0.0, 0.5, 0.0], flip_h: false, flip_v: false };
    assert!(empty_window.cropped_to_aspect_ratio(1.0).is_none());

    assert_eq!(shape_outline("ellipse", r, usize::MAX).len(), MAX_OUTLINE_SEGMENTS);
    assert_eq!(shape_outline("heart", r, usize::MAX).len(), MAX_OUTLINE_SEGMENTS);
    assert!(shape_outline("roundRect", r, usize::MAX).len() <= MAX_OUTLINE_SEGMENTS);
    assert_eq!(shape_outline("ellipse", r, 0).len(), 12);

    let finite_state = PictureCropState::new(r, [0.0; 4], false, false);
    let safe_layout = HandleLayout::compute(&finite_state, f64::NAN, f64::INFINITY);
    assert!(safe_layout.frame.iter().all(|(_, p)| p.x.is_finite() && p.y.is_finite()));
    assert!(safe_layout.image.iter().all(|(_, p)| p.x.is_finite() && p.y.is_finite()));
    assert_eq!(hit_test(&finite_state, Pt2::new(50.0, 50.0), f64::NAN, 6.0, 14.0), None);
    assert_eq!(hit_test(&finite_state, Pt2::new(50.0, 50.0), -1.0, 6.0, 14.0), None);
}
