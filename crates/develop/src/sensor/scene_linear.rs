//! Scene-linear compositor output: developed frames in linear light for video/compositing
//! pipelines (storytold/craft-libs#7130, piece 3), instead of the still-image display rendering.
//!
//! [`develop_scene_linear`] runs the same sensor stages as the still-image path (normalisation,
//! white balance from a scene white, demosaicing) and then applies only the camera colour
//! transform plus exposure: no tone curve, no display transform, and no clamping to `[0, 1]` —
//! values above white and below black are kept as the sensor recorded them, so a compositor
//! receives the scene's linear light. A white surface at the clipping level lands at
//! `2^(BaselineExposure + extra)` in luminance, matching `filmcraft-dng`'s scene-linear Rec. 709
//! output. Existing still-image callers are untouched: this is an additional entry point, and
//! the still pipeline (`camera_raw`) does not call it.

use super::{Mat3, RawImage, Result, color};
use craft_color_transform::{REC2020, SRGB, Xy};
use craft_raw::RawError;

/// Linear primaries a scene-linear frame can be delivered in. `#[non_exhaustive]`: new
/// primaries may be added without breaking downstream matches.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum ScenePrimaries {
    /// Linear Rec. 709 (BT.709 primaries, D65) — what `filmcraft-dng` emits today.
    Rec709,
    /// Linear Rec. 2020 (BT.2020 primaries, D65) — the working space the still pipeline's
    /// camera transform already produces, with no conversion.
    #[default]
    Rec2020,
}

/// Options for [`develop_scene_linear`]. `#[non_exhaustive]`: new fields may be added without
/// breaking callers, so build it with [`Default`] and the `with_*` methods.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct SceneLinearOptions {
    /// Primaries of the output pixels.
    pub primaries: ScenePrimaries,
    /// Extra exposure in stops applied on top of the file's `BaselineExposure`. Must be
    /// finite; the total exponent actually applied is clamped to `[-16, 16]` stops, matching
    /// the still pipeline's baseline handling.
    pub extra_exposure_stops: f64,
}

impl Default for SceneLinearOptions {
    fn default() -> Self {
        Self { primaries: ScenePrimaries::Rec2020, extra_exposure_stops: 0.0 }
    }
}

impl SceneLinearOptions {
    /// Options delivering linear Rec. 2020 with no extra exposure.
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets `primaries`.
    pub fn with_primaries(mut self, primaries: ScenePrimaries) -> Self {
        self.primaries = primaries;
        self
    }

    /// Sets `extra_exposure_stops`.
    pub fn with_extra_exposure_stops(mut self, stops: f64) -> Self {
        self.extra_exposure_stops = stops;
        self
    }
}

/// Develop `raw` to scene-linear floats: white-balanced demosaiced camera RGB, through the
/// camera colour transform for scene white `wb_xy` into the requested primaries, scaled by
/// `2^(BaselineExposure + opts.extra_exposure_stops)`. No tone curve and no clamping: values
/// above 1.0 (hotter than the white level) and below 0.0 are preserved as recorded.
///
/// An error is returned for a non-finite extra exposure; everything else follows the sensor
/// stages' own validation.
pub fn develop_scene_linear(raw: &RawImage, method: super::Method, wb_xy: Xy, opts: &SceneLinearOptions) -> Result<crate::raster::Rgb32f> {
    if !opts.extra_exposure_stops.is_finite() {
        return Err(RawError::Unsupported("scene-linear exposure must be finite".into()));
    }
    let t = color::camera_transform(raw, wb_xy);
    // Scene-linear output normalises each site by its own local range: the sensor's black
    // level can vary across the frame, and a site at the stated white must read as white
    // wherever it sits. The still path keeps the common-range normalization.
    let camera = super::develop_full(raw, super::normalized_with(raw, true)?, method, Some(t.wb));
    let gain = 2f64.powf((t.baseline_exposure + opts.extra_exposure_stops).clamp(-16.0, 16.0));
    // Fold white balance and exposure into one matrix: out = gain · P · M · diag(wb) · camera.
    let primaries = match opts.primaries {
        ScenePrimaries::Rec2020 => Mat3::IDENTITY,
        ScenePrimaries::Rec709 => REC2020.to_space(&SRGB),
    };
    let total =
        primaries.mul(&t.matrix).mul(&Mat3::diag(f64::from(t.wb[0]), f64::from(t.wb[1]), f64::from(t.wb[2]))).0.map(|row| row.map(|v| v * gain));
    let m = Mat3(total);
    let mut img = camera;
    for px in img.data.iter_mut() {
        let out = m.apply([f64::from(px[0]), f64::from(px[1]), f64::from(px[2])]);
        for c in 0..3 {
            // The transform is finite in f64, but narrowing it can still overflow f32 (a
            // huge float sample times a large exposure). Refuse that instead of writing
            // ±Inf; normal scene-linear data is never clamped by this.
            if !out[c].is_finite() || out[c].abs() > f64::from(f32::MAX) {
                return Err(RawError::Unsupported("scene-linear value overflows f32".into()));
            }
            px[c] = out[c] as f32;
        }
    }
    Ok(img)
}

/// [`develop_scene_linear`] at the file's as-shot white.
pub fn develop_scene_linear_as_shot(raw: &RawImage, method: super::Method, opts: &SceneLinearOptions) -> Result<crate::raster::Rgb32f> {
    develop_scene_linear(raw, method, color::as_shot_white_xy(raw), opts)
}

#[cfg(test)]
mod tests {
    use super::super::{BlackLevel, ColorData, RawData, RawDevelopExt, RawFormat, Rect};
    use super::*;
    use crate::raster::Rgb32f;
    use craft_color_transform::D65;
    use craft_raw::Orientation;

    fn color_single(m: craft_raw::Matrix3, ill: u16, baseline_exposure: f64) -> ColorData {
        ColorData { illuminant: [ill, 0], color_matrix: [Some(m), None], baseline_exposure, ..Default::default() }
    }

    fn cam_a() -> craft_raw::Matrix3 {
        [[0.9, 0.2, -0.15], [-0.3, 1.25, 0.08], [0.02, -0.12, 0.85]]
    }

    /// A 2×1 three-channel raw (no CFA): `pixels` are per-channel u16 codes, `white` the
    /// per-channel white level they normalize against.
    fn raw_rgb(pixels: [[u16; 3]; 2], white: f32, baseline_exposure: f64) -> RawImage {
        RawImage {
            format: RawFormat::Dng,
            width: 2,
            height: 1,
            cpp: 3,
            data: RawData::U16(pixels.iter().flatten().copied().collect()),
            cfa: None,
            bits: 16,
            black: BlackLevel::default(),
            white: vec![white; 3],
            active_area: Rect::new(0, 0, 2, 1),
            crop: Rect::new(0, 0, 2, 1),
            orientation: Orientation::Normal,
            color: color_single(cam_a(), 21, baseline_exposure),
            wb_multipliers: None,
            linearized: true,
            linearization_table: None,
            pixel_aspect: 1.0,
            opcodes: Default::default(),
            camera: Default::default(),
            cinema: Default::default(),
            lens_metadata: Default::default(),
            level_sources: Default::default(),
            notices: Default::default(),
        }
    }

    fn px(img: &Rgb32f, i: usize) -> [f32; 3] {
        img.data[i]
    }

    /// Codes for a neutral surface at `level` × the camera neutral (so normalized camera RGB
    /// is `level × neutral`, which white-balances to a neutral).
    fn neutral_codes(level: f64, white: f32) -> [u16; 3] {
        let color = color_single(cam_a(), 21, 0.0);
        let n = color::camera_neutral(&color, D65);
        std::array::from_fn(|c| (n[c] * f64::from(white) * level).round().clamp(0.0, 65535.0) as u16)
    }

    #[test]
    fn values_above_white_are_kept_not_clamped() {
        // White level 20000: the second pixel is a neutral at 2× the white level before
        // colour, far above anything a display rendering would keep.
        let raw = raw_rgb([neutral_codes(1.0, 20000.0), neutral_codes(2.0, 20000.0)], 20000.0, 0.0);
        let out = develop_scene_linear(&raw, super::super::Method::Bilinear, D65, &SceneLinearOptions::default()).unwrap();
        let hot = px(&out, 1);
        assert!(hot.iter().all(|&v| v > 1.5), "scene-linear keeps >1: {hot:?}");
        let white = px(&out, 0);
        assert!(white.iter().all(|&v| (v - 1.0).abs() < 0.05), "clipped white at 1.0 (baseline 0): {white:?}");
        assert!(hot[0] > white[0] * 1.8 && hot[1] > white[1] * 1.8, "{hot:?} vs {white:?}");
    }

    #[test]
    fn baseline_and_extra_exposure_double_the_white() {
        let raw0 = raw_rgb([[32768, 32768, 32768], [0, 0, 0]], 32768.0, 0.0);
        let raw1 = raw_rgb([[32768, 32768, 32768], [0, 0, 0]], 32768.0, 1.0);
        let base = develop_scene_linear(&raw0, super::super::Method::Bilinear, D65, &SceneLinearOptions::default()).unwrap();
        let based = develop_scene_linear(&raw1, super::super::Method::Bilinear, D65, &SceneLinearOptions::default()).unwrap();
        for c in 0..3 {
            let ratio = px(&based, 0)[c] / px(&base, 0)[c];
            assert!((ratio - 2.0).abs() < 0.05, "BaselineExposure +1 doubles channel {c}: ratio {ratio}");
        }
        let extra =
            develop_scene_linear(&raw0, super::super::Method::Bilinear, D65, &SceneLinearOptions::new().with_extra_exposure_stops(1.0)).unwrap();
        for c in 0..3 {
            let ratio = px(&extra, 0)[c] / px(&base, 0)[c];
            assert!((ratio - 2.0).abs() < 0.05, "extra stop doubles channel {c}: ratio {ratio}");
        }
    }

    #[test]
    fn white_stays_white_in_both_primaries_but_saturation_differs() {
        let raw = raw_rgb([[65535, 20000, 20000], neutral_codes(1.0, 65535.0)], 65535.0, 0.0);
        let r2020 =
            develop_scene_linear(&raw, super::super::Method::Bilinear, D65, &SceneLinearOptions::new().with_primaries(ScenePrimaries::Rec2020))
                .unwrap();
        let r709 = develop_scene_linear(&raw, super::super::Method::Bilinear, D65, &SceneLinearOptions::new().with_primaries(ScenePrimaries::Rec709))
            .unwrap();
        // The neutral second pixel is (near-)neutral in both spaces.
        for img in [&r2020, &r709] {
            let w = px(img, 1);
            let spread = w.iter().cloned().fold(f32::MIN, f32::max) - w.iter().cloned().fold(f32::MAX, f32::min);
            assert!(spread < 0.05, "neutral stays neutral: {w:?}");
        }
        // The saturated red pixel lands outside the 709 gamut differently than in 2020.
        assert!((px(&r2020, 0)[0] - px(&r709, 0)[0]).abs() > 0.05, "{} vs {}", px(&r2020, 0)[0], px(&r709, 0)[0]);
    }

    /// Black level varying across the frame must not tint scene-linear output: both columns
    /// sit at the stated white level and must both read white (1.0, or 2.0 at +1 EV), in both
    /// primaries. With the still path's common-range denominator the second column would read
    /// 0.9 / 1.8 here.
    #[test]
    fn a_varying_black_level_does_not_tint_the_scene_linear_output() {
        let mut raw = raw_rgb([[1100, 1100, 1100], [1100, 1100, 1100]], 1100.0, 0.0);
        raw.black = BlackLevel { repeat_rows: 1, repeat_cols: 1, values: vec![100.0], delta_h: vec![0.0, 100.0], delta_v: vec![] };
        raw.color = ColorData::default();
        for primaries in [ScenePrimaries::Rec709, ScenePrimaries::Rec2020] {
            for (stops, expected) in [(0.0, 1.0f32), (1.0, 2.0)] {
                let opts = SceneLinearOptions::new().with_primaries(primaries).with_extra_exposure_stops(stops);
                let out = develop_scene_linear(&raw, super::super::Method::Bilinear, D65, &opts).unwrap();
                for i in 0..2 {
                    for c in 0..3 {
                        let got = px(&out, i)[c];
                        assert!((got - expected).abs() < 1e-3, "{primaries:?} pixel {i} channel {c} at {stops} EV: {got} (want {expected})");
                    }
                }
            }
        }
    }

    /// A transform that is finite in `f64` can still overflow `f32`: that is rejected as an
    /// error, never written as ±Inf, while ordinary huge values stay unclamped.
    #[test]
    fn a_value_that_overflows_f32_is_rejected_not_infinite() {
        let mut raw = raw_rgb([[0; 3], [0; 3]], 1.0, 0.0);
        raw.black = BlackLevel::default();
        raw.white = vec![1.0; 3];
        raw.data = RawData::F32(vec![1e36; 6]);
        raw.linearized = true;
        let out = develop_scene_linear(&raw, super::super::Method::Bilinear, D65, &SceneLinearOptions::default()).unwrap();
        assert!(px(&out, 0).iter().all(|v| v.is_finite() && *v > 1e35), "{:?}", px(&out, 0));
        let opts = SceneLinearOptions::new().with_extra_exposure_stops(16.0);
        assert!(matches!(develop_scene_linear(&raw, super::super::Method::Bilinear, D65, &opts), Err(RawError::Unsupported(_))));
    }

    /// Overflow before exposure and overflow when narrowing the final output are different
    /// failures: a huge sample over a tiny local range overflows during normalization (the
    /// still path silently maps that to black), while a sample that normalizes exactly can
    /// still overflow only after the exposure-scaled matrix is narrowed to f32.
    #[test]
    fn normalization_overflow_is_distinct_from_output_overflow() {
        let mut early = raw_rgb([[0; 3], [0; 3]], 1.0, 0.0);
        early.data = RawData::F32(vec![1e38; 6]);
        early.white = vec![1.0; 3];
        // Local range 0.25, so the normalized sample is 4e38, past f32::MAX (~3.4e38).
        early.black = BlackLevel::uniform(0.75);
        let early_err = develop_scene_linear(&early, super::super::Method::Bilinear, D65, &SceneLinearOptions::default()).unwrap_err();
        assert!(matches!(&early_err, RawError::Unsupported(m) if m.contains("normalization")), "{early_err:?}");

        // The still path is unchanged: the non-finite normalized value still becomes zero.
        let still = early.develop_balanced(super::super::Method::Bilinear, [1.0, 1.0, 1.0]).unwrap();
        assert!(still.data.iter().flatten().all(|&v| v == 0.0), "still path maps the overflow to black: {:?}", px(&still, 0));

        // Normalization is exact here (range 1); only the 16-stop exposure overflows f32.
        let mut late = raw_rgb([[0; 3], [0; 3]], 1.0, 0.0);
        late.data = RawData::F32(vec![1e36; 6]);
        late.white = vec![1.0; 3];
        let opts = SceneLinearOptions::new().with_extra_exposure_stops(16.0);
        let late_err = develop_scene_linear(&late, super::super::Method::Bilinear, D65, &opts).unwrap_err();
        assert!(matches!(&late_err, RawError::Unsupported(m) if m.contains("value overflows")), "{late_err:?}");
        assert_ne!(early_err.to_string(), late_err.to_string(), "the two overflow points report differently");
    }

    #[test]
    fn non_finite_exposure_is_an_error() {
        let raw = raw_rgb([[1, 1, 1], [1, 1, 1]], 65535.0, 0.0);
        for stops in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            let opts = SceneLinearOptions::new().with_extra_exposure_stops(stops);
            assert!(develop_scene_linear(&raw, super::super::Method::Bilinear, D65, &opts).is_err(), "{stops}");
        }
    }

    #[test]
    fn as_shot_entry_point_matches_explicit_white() {
        let mut raw = raw_rgb([[40000, 30000, 20000], [10000, 10000, 10000]], 65535.0, -0.5);
        raw.color.as_shot_white_xy = Some([D65.x, D65.y]);
        let opts = SceneLinearOptions::new().with_primaries(ScenePrimaries::Rec709);
        let a = develop_scene_linear_as_shot(&raw, super::super::Method::Bilinear, &opts).unwrap();
        let b = develop_scene_linear(&raw, super::super::Method::Bilinear, D65, &opts).unwrap();
        assert_eq!(a.data, b.data);
    }

    #[test]
    fn still_image_entry_points_are_unchanged_by_this_module() {
        // The still path (develop_balanced) knows nothing of scene-linear options: calling it
        // twice yields identical output, and the scene-linear result differs by the exposure
        // gain applied on top — no shared mutable state leaks between the paths.
        let raw = raw_rgb([[50000, 40000, 30000], [20000, 20000, 20000]], 65535.0, 0.25);
        let still1 = raw.develop_balanced(super::super::Method::Bilinear, [1.0, 1.0, 1.0]).unwrap();
        let _ = develop_scene_linear(&raw, super::super::Method::Bilinear, D65, &SceneLinearOptions::default()).unwrap();
        let still2 = raw.develop_balanced(super::super::Method::Bilinear, [1.0, 1.0, 1.0]).unwrap();
        assert_eq!(still1.data, still2.data);
    }
}
