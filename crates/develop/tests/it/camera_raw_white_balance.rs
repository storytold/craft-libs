//! Temperature and Tint in the Camera Raw Filter follow measured curves per channel, not fixed
//! channel gains (storytold/photocraft#12228). The expected levels are the measurements the
//! curves were fitted to (see `camera_raw::white_balance`), with a tolerance.

use craft_develop::camera_raw::{CameraRaw, DevelopInputs, DevelopRegion, develop, develop_region, per_pixel, white_balance_steps};

fn settings(temperature: f32, tint: f32) -> CameraRaw {
    let mut p = CameraRaw::default();
    p.temperature = temperature;
    p.tint = tint;
    p
}

/// One grey pixel at 8-bit `level`, developed, as 8-bit levels.
fn grey(p: &CameraRaw, level: f32, inputs: &DevelopInputs) -> [f32; 3] {
    let v = level / 255.0;
    let mut px = vec![[v, v, v, 1.0]];
    develop(&mut px, 1, 1, p, inputs, false);
    [px[0][0] * 255.0, px[0][1] * 255.0, px[0][2] * 255.0]
}

/// An original synthetic image: a grey ramp across, a colour sweep down.
fn image(w: usize, h: usize) -> Vec<[f32; 4]> {
    (0..w * h)
        .map(|i| {
            let (x, y) = ((i % w) as f32 / (w - 1) as f32, (i / w) as f32 / (h - 1) as f32);
            [x * (1.0 - y) + y * 0.9, x * (1.0 - y) + y * 0.3 * x, x * (1.0 - y) + y * (1.0 - x) * 0.7, 1.0]
        })
        .collect()
}

#[test]
fn temperature_moves_mid_grey_as_measured() {
    // Measured: mid grey 128 at Temperature −50 becomes about 102 / 146 / 211. The earlier fixed
    // gains made it 118 / 129 / 139.
    let g = grey(&settings(-50.0, 0.0), 128.0, &DevelopInputs::default());
    assert!((g[0] - 102.0).abs() < 3.0 && (g[1] - 146.0).abs() < 3.0 && (g[2] - 211.0).abs() < 3.0, "{g:?}");
}

#[test]
fn temperature_moves_darks_more_than_gains_would() {
    // The curves lift blue most in the darks: at Temperature −50, a dark grey's blue grows by a
    // larger factor than a light grey's (a gain would scale both alike in linear light).
    let inputs = DevelopInputs::default();
    let p = settings(-50.0, 0.0);
    let ratio = |level: f32| {
        let g = grey(&p, level, &inputs);
        (g[2] / 255.0).powf(2.2) / (level / 255.0).powf(2.2)
    };
    assert!(ratio(40.0) > ratio(200.0) * 1.2, "dark {} light {}", ratio(40.0), ratio(200.0));
}

#[test]
fn a_prophoto_document_develops_a_colour_like_an_srgb_one() {
    // The same red, in an sRGB document and in a ProPhoto one (its ProPhoto numbers), under
    // Temperature −100: both develop to the same colour.
    let p = settings(-100.0, 0.0);
    let srgb_in = [0.8f32, 0.1, 0.1];
    let mut a = vec![[srgb_in[0], srgb_in[1], srgb_in[2], 1.0]];
    develop(&mut a, 1, 1, &p, &DevelopInputs::default(), false);
    // sRGB-encoded to ProPhoto (gamma 1.8) through linear light and the fixed matrix.
    let lin = srgb_in.map(|v| if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) });
    let m = [[0.529_345f32, 0.330_072, 0.140_580], [0.098_374, 0.873_461, 0.028_167], [0.016_883, 0.117_672, 0.865_444]];
    let pro = m.map(|r| (r[0] * lin[0] + r[1] * lin[1] + r[2] * lin[2]).powf(1.0 / 1.8));
    let pro_inputs = DevelopInputs { encoding_gamma: 1.8, ..DevelopInputs::default() };
    let mut b = vec![[pro[0], pro[1], pro[2], 1.0]];
    develop(&mut b, 1, 1, &p, &pro_inputs, false);
    // Back to sRGB-encoded.
    let inv = [[2.034_078f32, -0.727_334, -0.306_739], [-0.228_813, 1.231_731, -0.002_920], [-0.008_570, -0.153_286, 1.161_857]];
    let bl = [b[0][0], b[0][1], b[0][2]].map(|v| v.max(0.0).powf(1.8));
    let back = inv
        .map(|r| r[0] * bl[0] + r[1] * bl[1] + r[2] * bl[2])
        .map(|v| if v <= 0.003_130_8 { v * 12.92 } else { 1.055 * v.max(0.0).powf(1.0 / 2.4) - 0.055 });
    for k in 0..3 {
        assert!((back[k] - a[0][k]).abs() < 0.01, "ProPhoto {back:?} vs sRGB {:?}", a[0]);
    }
}

#[test]
fn a_region_develops_like_the_same_part_of_the_frame() {
    let (w, h) = (48, 32);
    let p = settings(35.0, -20.0);
    let inputs = DevelopInputs::default();
    let mut frame = image(w, h);
    develop(&mut frame, w, h, &p, &inputs, false);
    let (origin, size) = ([10, 6], [20, 14]);
    let source = image(w, h);
    let mut part: Vec<[f32; 4]> = (0..size[1]).flat_map(|y| source[(origin[1] + y) * w + origin[0]..][..size[0]].to_vec()).collect();
    assert!(develop_region(&mut part, DevelopRegion { frame_size: [w, h], origin, size }, &p, &inputs, false));
    for y in 0..size[1] {
        for x in 0..size[0] {
            assert_eq!(part[y * size[0] + x], frame[(origin[1] + y) * w + origin[0] + x]);
        }
    }
}

#[test]
fn the_gpu_plan_leaves_white_balance_to_the_cpu_and_describes_it() {
    let inputs = DevelopInputs::default();
    let p = settings(20.0, 10.0);
    assert!(per_pixel(&p, &inputs, 16, 16, false, None).is_none());
    let steps = white_balance_steps(&p);
    assert_eq!(steps.len(), 2);
    assert!(steps.iter().all(|s| s.fix.as_ref().is_some_and(|f| f.len() == craft_develop::camera_raw::FIX_GRID.pow(3))));
    assert!(white_balance_steps(&settings(0.0, 0.0)).is_empty());
    let mut exposure = CameraRaw::default();
    exposure.exposure = 0.5;
    assert!(per_pixel(&exposure, &inputs, 16, 16, false, None).is_some());
}

#[test]
fn hostile_values_are_safe() {
    let inputs = DevelopInputs::default();
    for (t, tn) in [(f32::NAN, 0.0), (f32::INFINITY, f32::NEG_INFINITY), (1e9, -1e9), (-100.0, 100.0)] {
        let mut px = vec![[0.5, f32::NAN, 2.0, 1.0], [-1.0, 0.0, 1.0, 1.0]];
        develop(&mut px, 2, 1, &settings(t, tn), &inputs, true);
        let mut empty: Vec<[f32; 4]> = Vec::new();
        develop(&mut empty, 0, 0, &settings(t, tn), &inputs, false);
    }
}
