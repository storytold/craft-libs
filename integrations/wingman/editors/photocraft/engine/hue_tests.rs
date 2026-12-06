#[test]
fn hue_wheel_remaps_only_selected_shades_through_red_and_undo_restores_them() {
    let mut s = session(16, "rgb");
    paint(&mut s, |x, _| if x == 2 { [0., 0., 1., 0.5] } else { [0., 1., 0., 0.5] });
    let before = pixels(&s);
    let p = json!({"from":[90,150],"to":[330,30],"scope":"selection"});
    assert!(s.execute(REMAP_HUE, p.clone()).is_err());
    s.execute("select.rect", json!({"x":0,"y":0,"width":3,"height":1})).unwrap();
    s.execute(REMAP_HUE, p).unwrap();
    let red = rgba(&s, 0, 0);
    assert!(red[0] > 0.99 && red[1] < 0.01 && red[2] < 0.01);
    assert_eq!(red[3], before[0][3]);
    assert_eq!(rgba(&s, 2, 0), before[2]);
    assert_eq!(rgba(&s, 3, 0), before[3]);
    s.undo();
    assert_eq!(pixels(&s), before);
}

#[test]
fn hue_selection_keeps_distant_tiles_native_alpha_and_hdr_bytes() {
    let mut surface = Surface::new(photocraft_doc::PixelFormat::RGBA32F);
    let green = [0.0, 1.0, 0.0, 0.375];
    for (x, pixel) in [(0, green), (1, [0.0, 1.0, 0.0, 0.0]), (2, [1.5, 2.0, 0.5, 0.8]), (3, green), (90_000, green)] {
        surface.write_pixel(x, 0, &pixel);
    }
    let mut selection = Surface::new(photocraft_doc::PixelFormat::GRAY8);
    selection.fill_rect(Rect::new(0, 0, 3, 1), &[0.5]);
    let remote = photocraft_geom::TileCoord::containing(90_000, 0);
    let untouched = surface.tile(remote).unwrap().clone();
    let bytes = surface.to_interleaved(Rect::new(0, 0, 4, 1));
    hue_range::apply(&mut surface, Some((&selection, selection.content_bounds())), Rect::new(0, 0, 100_000, 100_000), [90.0, 150.0], [0.0, 0.0]).unwrap();
    let after = surface.to_interleaved(Rect::new(0, 0, 4, 1));
    assert_eq!(&after[12..], &bytes[12..], "alpha, hidden, HDR, and unselected pixels retain their exact bytes");
    let coverage = selection.sample_channel(0, 0, 0);
    assert_eq!(surface.rgba(0, 0), [coverage, 1.0 - coverage, 0.0, 0.375]);
    assert!(std::sync::Arc::ptr_eq(surface.tile(remote).unwrap(), &untouched));
    assert_eq!(surface.tile_count(), 2);
}

#[test]
fn hue_remap_handles_implicit_color_and_selection_defaults_within_the_canvas() {
    let mut s = session(8, "rgb");
    s.edit("defaults", |doc, active| {
        let mut mask = Surface::with_default(photocraft_doc::PixelFormat::GRAY8, &[1.0]);
        mask.write_pixel(0, 0, &[0.0]);
        doc.selection = Some(mask);
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        *surface = Surface::with_default(surface.format(), &[0.0, 1.0, 0.0, 1.0]);
        Ok(())
    })
    .unwrap();
    s.execute(REMAP_HUE, json!({"from":[90,150],"to":[0,0],"scope":"selection"})).unwrap();
    assert_eq!(rgba(&s, 0, 0), [0.0, 1.0, 0.0, 1.0]);
    assert_eq!(rgba(&s, 47, 31), [1.0, 0.0, 0.0, 1.0]);
    assert_eq!(rgba(&s, 48, 31), [0.0, 1.0, 0.0, 1.0]);
}

#[test]
fn hue_smart_filter_respects_explicit_pixels_and_skips_invalid_saved_parameters() {
    let mut s = smart_session();
    s.execute("select.editInQuickMaskMode", json!({"on":true})).unwrap();
    let mut p = json!({"scope":"layer","from":[0,360],"to":[0,0]});
    assert!(s.execute(REMAP_HUE, p.clone()).is_err());
    p["target"] = json!("pixels");
    s.execute(REMAP_HUE, p.clone()).unwrap();
    assert_eq!(smart_filters_of(&s).len(), 1);
    p["from"] = json!([0, 0]);
    assert!(s.execute(REMAP_HUE, p.clone()).is_err());
    s.execute("layer.smartFilter.setVisible", json!({"index":0})).unwrap();
    let hidden = flatten(&s);
    s.execute("layer.smartFilter.setParams", json!({"index":0,"params":p})).unwrap();
    s.execute("layer.smartFilter.setVisible", json!({"index":0})).unwrap();
    assert_eq!(flatten(&s), hidden);
}

#[test]
fn hue_smart_filter_cannot_capture_or_inherit_another_filters_mask() {
    let select = |s: &mut Session| {
        s.execute("select.rect", json!({"x":0,"y":0,"width":12,"height":8})).unwrap();
    };
    let remap = |s: &mut Session, scope: &str| s.execute(REMAP_HUE, json!({"from":[0,360],"to":[0,0],"scope":scope}));
    let mut s = smart_session();
    let original = flatten(&s);
    select(&mut s);
    remap(&mut s, "selection").unwrap();
    let after = flatten(&s);
    assert!(changed(original[5], after[5]) > 0.1);
    assert_eq!(original[15], after[15]);
    assert_eq!(smart_filters_of(&s).len(), 1);
    s.execute("select.deselect", json!({})).unwrap();
    let before = s.active().unwrap().doc.clone();
    assert!(remap(&mut s, "layer").is_err(), "an existing filter mask would silently clip the whole layer");
    assert!(std::sync::Arc::ptr_eq(&before, &s.active().unwrap().doc));

    let mut s = smart_session();
    remap(&mut s, "layer").unwrap();
    select(&mut s);
    let before = s.active().unwrap().doc.clone();
    assert!(remap(&mut s, "selection").is_err(), "the shared mask would clip an existing filter");
    assert!(std::sync::Arc::ptr_eq(&before, &s.active().unwrap().doc));
    assert_eq!(smart_filters_of(&s).len(), 1);

    let mut s = smart_session();
    s.edit("cache-only smart object", |doc, active| {
        let LayerContent::Smart(sm) = &mut doc.layer_mut(active.unwrap()).unwrap().content else { panic!("expected a smart object") };
        sm.source = photocraft_doc::SmartSource::Linked { path: String::new() };
        Ok(())
    })
    .unwrap();
    select(&mut s);
    let steps = s.active().unwrap().history.past_len();
    assert!(remap(&mut s, "selection").is_err(), "a cache-only fallback cannot store an independent selection");
    assert!(smart_filters_of(&s).is_empty());
    assert_eq!(s.active().unwrap().history.past_len(), steps);
}
