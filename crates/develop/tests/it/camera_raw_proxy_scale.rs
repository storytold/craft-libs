//! The RAW Develop preview develops a proxy (the photo scaled down) at its `pixel_scale`; Clarity
//! and Detail on it should look like the full-size develop scaled down to the proxy's size, so the
//! look does not change when the full-size refinement replaces the proxy (photocraft#21755).

use craft_develop::camera_raw::{CameraRaw, DevelopInputs, develop};

/// An original synthetic photo: soft gradients, a ripple a few dozen pixels across, a few
/// hard-edged shapes and fine noise.
fn photo(w: usize, h: usize) -> Vec<[f32; 4]> {
    (0..w * h)
        .map(|i| {
            let (x, y) = ((i % w) as f32 / w as f32, (i / w) as f32 / h as f32);
            let wave = 0.1 * (x * 75.0).sin() * (y * 50.0).sin();
            let mut v = [0.25 + 0.4 * x + wave, 0.3 + 0.3 * y + wave, 0.5 - 0.25 * x * y + wave];
            let (dx, dy) = (x - 0.35, y - 0.5);
            if dx * dx + dy * dy < 0.04 {
                v = [0.8, 0.7, 0.35];
            }
            if (0.6..0.8).contains(&x) && (0.2..0.7).contains(&y) {
                v = [0.15, 0.2, 0.3];
            }
            // Fine noise: an integer hash per pixel and channel.
            let noise = |c: usize| {
                let mut n = (i as u32).wrapping_mul(2_654_435_761).wrapping_add(c as u32 * 40_503);
                n ^= n >> 15;
                n = n.wrapping_mul(2_246_822_519);
                n ^= n >> 13;
                (n % 1000) as f32 / 1000.0 - 0.5
            };
            [v[0] + 0.06 * noise(0), v[1] + 0.06 * noise(1), v[2] + 0.06 * noise(2), 1.0]
        })
        .collect()
}

/// `px` (`w × h`) with every `k × k` block averaged into one pixel.
fn shrink(px: &[[f32; 4]], w: usize, h: usize, k: usize) -> Vec<[f32; 4]> {
    let (sw, sh) = (w / k, h / k);
    (0..sw * sh)
        .map(|i| {
            let (bx, by) = (i % sw * k, i / sw * k);
            let mut sum = [0.0f32; 4];
            for y in by..by + k {
                for q in &px[y * w + bx..y * w + bx + k] {
                    for c in 0..4 {
                        sum[c] += q[c];
                    }
                }
            }
            sum.map(|s| s / (k * k) as f32)
        })
        .collect()
}

/// The mean absolute difference of the colour channels.
fn mean_diff(a: &[[f32; 4]], b: &[[f32; 4]]) -> f32 {
    a.iter().zip(b).map(|(p, q)| (0..3).map(|c| (p[c] - q[c]).abs()).sum::<f32>()).sum::<f32>() / (a.len() * 3) as f32
}

/// How far the proxy develop is from the full-size develop scaled down, and how far the scaled-down
/// develop is from the scaled-down photo (the effect the proxy should show).
fn proxy_error(p: &CameraRaw, w: usize, h: usize, k: usize) -> (f32, f32) {
    let src = photo(w, h);
    let mut full = src.clone();
    develop(&mut full, w, h, p, &DevelopInputs::default(), false);
    let truth = shrink(&full, w, h, k);
    let small = shrink(&src, w, h, k);
    let mut proxy = small.clone();
    let inputs = DevelopInputs { pixel_scale: 1.0 / k as f32, ..DevelopInputs::default() };
    develop(&mut proxy, w / k, h / k, p, &inputs, false);
    let mut plain = small;
    develop(&mut plain, w / k, h / k, &CameraRaw::default(), &inputs, false);
    (mean_diff(&proxy, &truth), mean_diff(&truth, &plain))
}

fn settings(f: impl FnOnce(&mut CameraRaw)) -> CameraRaw {
    let mut p = CameraRaw::default();
    f(&mut p);
    p
}

#[test]
fn clarity_on_a_small_proxy_looks_like_the_full_size_develop_scaled_down() {
    // A proxy 60 px across: a minimum radius of 3 proxy pixels is 60 full-size pixels here.
    let (err, effect) = proxy_error(&settings(|p| p.clarity = 100.0), 1200, 800, 20);
    eprintln!("clarity err {err} effect {effect}");
    assert!(effect > 0.01, "the test photo shows Clarity ({effect})");
    assert!(err < 0.25 * effect, "proxy Clarity is off by {err}, the effect is {effect}");
}

#[test]
fn sharpening_on_a_proxy_is_no_stronger_than_the_full_size_develop_scaled_down() {
    let p = settings(|p| {
        p.sharpen_amount = 150.0;
        p.sharpen_radius = 1.0;
    });
    let (err, effect) = proxy_error(&p, 1200, 800, 8);
    eprintln!("sharpen err {err} effect {effect}");
    // One proxy pixel is 8 full-size ones: what sharpening adds there is far below a level step.
    assert!(err < 1.0 / 255.0, "proxy sharpening is off by {err} (effect {effect})");
}

#[test]
fn noise_reduction_on_a_proxy_keeps_the_detail_the_full_size_develop_keeps() {
    for (name, p) in [("luminance", settings(|p| p.noise_luminance = 100.0)), ("colour", settings(|p| p.noise_color = 100.0))] {
        let (err, effect) = proxy_error(&p, 1200, 800, 8);
        eprintln!("{name} err {err} effect {effect}");
        assert!(err < 1.0 / 255.0, "proxy {name} noise reduction is off by {err} (effect {effect})");
    }
}

#[test]
fn faint_luminance_noise_reduction_on_a_near_flat_proxy_stays_finite() {
    // A weak filter on a small proxy has a tiny `eps`; rounding in the variance must not cancel it.
    let p = settings(|p| p.noise_luminance = 2.796_176_7);
    let inputs = DevelopInputs { pixel_scale: 0.125, ..DevelopInputs::default() };
    let (w, h) = (64, 48);
    for step in 0..400u32 {
        let v = 0.2 + step as f32 * 0.009;
        // Values a few ulps apart: a patch that is flat to f32 rounding.
        let mut px: Vec<[f32; 4]> = (0..w * h)
            .map(|i| {
                let u = f32::from_bits(v.to_bits() + ((i as u32).wrapping_mul(2_654_435_761) >> 30));
                [u, u, u, 1.0]
            })
            .collect();
        develop(&mut px, w, h, &p, &inputs, true);
        assert!(px.iter().all(|q| q.iter().all(|c| c.is_finite())), "a near-flat {v} proxy develops to NaN");
    }
}
