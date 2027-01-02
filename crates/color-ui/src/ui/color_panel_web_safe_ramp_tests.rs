use super::*;
use craft_ui::testing::trial;

#[trial]
fn web_safe_bands_follow_the_display_pixels_and_reuse_the_same_size() {
    let mut pick = RampPick::new(Srgba::BLACK, false);
    let ramp = ColorRamp::new("Ramp", RampKind::Spectrum, Bind::bound(&mut pick)).web_safe(true);
    let mut cache = Cache::default();
    let ends = ColorRamp::default_ends();
    let size = (419, 256);
    let colors = ramp.colors(&mut cache, ends, size);
    assert_eq!(colors.len(), 419 * 256);
    assert!(colors[..419].iter().all(|&c| c == Color32::WHITE));
    assert!(colors[255 * 419..].iter().all(|&c| c == Color32::BLACK));
    let green: Vec<_> = colors.as_chunks::<419>().0.iter().map(|row| row[139]).collect();
    assert_eq!(green[12], Color32::WHITE);
    assert_eq!(green[13], Color32::from_rgb(204, 255, 204));
    assert_eq!(green[128], Color32::GREEN);
    assert_eq!(green[242], Color32::from_rgb(0, 51, 0));
    assert_eq!(green[243], Color32::BLACK);
    assert!(Arc::ptr_eq(&colors, &ramp.colors(&mut cache, ends, size)));
    let larger = ramp.colors(&mut cache, ends, (838, 512));
    assert_eq!(larger.len(), 838 * 512);
    assert!(!Arc::ptr_eq(&colors, &larger));
}

#[trial]
fn web_safe_runs_and_picks_agree_for_every_ramp() {
    let ends = [Srgba::rgb(0.9, 0.6, 0.1), Srgba::rgb(0.2, 0.4, 0.8)];
    let bar = Rect::from_min_size(Pos2::ZERO, egui::vec2(101.0, 49.0));
    let size = (101, 49);
    for kind in [RampKind::Spectrum, RampKind::CmykSpectrum, RampKind::Grayscale, RampKind::Between] {
        let mut pick = RampPick::new(Srgba::BLACK, false);
        let ramp = ColorRamp::new("Ramp", kind, Bind::bound(&mut pick)).web_safe(true);
        let colors = ramp.colors(&mut Cache::default(), ends, size);
        let mesh = ramp_mesh(bar, &colors, true, size);
        let mut covered = 0;
        for quad in mesh.vertices.as_chunks::<4>().0 {
            let color = quad[0].color;
            assert!(quad.iter().all(|v| v.color == color));
            assert!(color.to_array().into_iter().all(|v| v % 51 == 0));
            let left = quad[0].pos.x as usize;
            let right = quad[3].pos.x as usize;
            let row = quad[0].pos.y as usize;
            assert_eq!(row * 101 + left, covered);
            assert!(colors[covered..row * 101 + right].iter().all(|&c| c == color));
            covered += right - left;
        }
        assert_eq!(covered, 101 * 49);
        for (x, y) in [(0.333, 0.01), (0.5, 0.99), (1.0, 1.0), centre_of((10, 3))] {
            let spot = ramp.spot_at(ends, x, y, false, size);
            let col = ((x * 101.0) as usize).min(100);
            let row = ((y * 49.0) as usize).min(48);
            assert_eq!(Color32::from(spot.pick.color), colors[row * 101 + col]);
            assert!((spot.at.0 - x).abs() <= 0.5 / 101.0 + f32::EPSILON);
            assert!((spot.at.1 - y).abs() <= 0.5 / 49.0 + f32::EPSILON);
        }
    }
}
