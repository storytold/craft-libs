//! Point Color for rendered (display-referred) pixels: what one sample does to the colours around it.
//!
//! New here, not moved from LightCraft, whose [`crate::colorops::PointK`] stays as it is so its edits keep their look.
//! The strengths and the reach follow levels measured in the reference application
//! ([photocraft#22624](https://github.com/storytold/photocraft/pull/22624)): in linear ProPhoto RGB, a hue shift turns
//! the hue and keeps saturation and value, a saturation shift scales the saturation alone, and a luminance shift is an
//! exposure change. How far a sample reaches in saturation and luminance is a [`Band`] of four values set from the
//! sample. Variance keeps `PointK`'s formula, over the new reach.
//!
//! Not measured, and chosen here: the negative side of Hue and Luminance and the positive side of Saturation (the
//! measured strength, mirrored), the width of the hue band, and how the three single ranges scale their bands (as
//! `PointK` scales them).

use craft_color_transform::oklab::{OkLab, lab_to_lch, lch_to_lab};
use craft_color_transform::{PROPHOTO, SRGB};
use craft_develop_model::PointColor;

/// Hue +100 turns the hue by this many degrees (about 50° in OkLCh at a saturated red).
const HUE_TURN: f64 = 35.0;
/// Saturation −100 takes this share of the saturation away.
const SATURATION_SHARE: f64 = 0.47;
/// Luminance +100 adds this many stops.
const LUMINANCE_STOPS: f64 = 1.226;
/// Variance ±100 moves a colour by this share of its distance from the sample, as `PointK` does.
const VARIANCE_SHARE: f64 = 0.8;
/// How far from the sample's saturation the change stays full, and over how much more it fades, at the default range.
const SATURATION_REACH: (f64, f64) = (0.177, 0.55);
/// The same for luminance: the value on a 1/2.2 power scale.
const LUMINANCE_REACH: (f64, f64) = (0.086, 0.771);
/// The same for hue, in degrees.
const HUE_REACH: (f64, f64) = (11.5, 11.5);
/// The share of its default reach a sample keeps at Range 0.
const RANGE_FLOOR: f64 = 0.49;
/// The value scale luminance is measured on.
const VALUE_POWER: f64 = 1.0 / 2.2;
/// Below this saturation a sample has no hue to speak of and reaches every hue.
const GREY_SAMPLE: f64 = 0.08;
/// Colours this grey have no hue: a sample with one leaves them, fading in up to the second value.
const GREY_COLOUR: (f64, f64) = (0.02, 0.1);

/// How far a sample reaches along one axis: nothing up to `start`, all from `full` to `fade`, nothing from `end`.
/// The four values need not lie evenly around the sample.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Band {
    pub start: f64,
    pub full: f64,
    pub fade: f64,
    pub end: f64,
}

impl Band {
    /// The band around `at`: full within `flat` of it, then falling to nothing over `ramp`.
    fn around(at: f64, (flat, ramp): (f64, f64), scale: f64) -> Band {
        let (flat, ramp) = (flat * scale, ramp * scale);
        Band { start: at - flat - ramp, full: at - flat, fade: at + flat, end: at + flat + ramp }
    }

    /// How much of the change a colour at `v` takes, 0 to 1.
    fn weight(&self, v: f64) -> f64 {
        let rise = (v - self.start) / (self.full - self.start).max(f64::EPSILON);
        let fall = (self.end - v) / (self.end - self.fade).max(f64::EPSILON);
        rise.min(fall).clamp(0.0, 1.0)
    }
}

/// A Point Color sample ready to apply to colours in linear light on sRGB's primaries.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PointResponse {
    /// The sample in OkLCh (hue in radians), where Variance works.
    lch: [f32; 3],
    /// The sample's hue in linear ProPhoto RGB, degrees; `None` for a grey sample, which reaches every hue.
    hue: Option<f64>,
    hue_band: Band,
    saturation_band: Band,
    luminance_band: Band,
    turn: f64,
    saturation: f64,
    stops: f64,
    variance: f32,
}

impl PointResponse {
    pub fn new(p: &PointColor) -> PointResponse {
        let share = |v: f64| if v.is_finite() { v.clamp(-100.0, 100.0) / 100.0 } else { 0.0 };
        let width = |v: f64| if v.is_finite() { v.clamp(0.0, 100.0) / 100.0 } else { 0.5 };
        let lch = [p.lum as f32, p.chroma.max(0.0) as f32, (p.hue as f32).to_radians()];
        let [hue, saturation, value] = to_hsv(oklab().to_rgb(lch_to_lab(lch)));
        let reach = RANGE_FLOOR + (1.0 - RANGE_FLOOR) * width(p.range) / 0.5;
        // A single range at 50 is the measured reach; at other values it scales as `PointK`'s half-widths do.
        let hue_scale = (0.1 + 0.6 * width(p.hue_range)) / 0.4;
        let saturation_scale = (0.02 + 0.12 * width(p.sat_range)) / 0.08;
        let luminance_scale = (0.05 + 0.4 * width(p.lum_range)) / 0.25;
        PointResponse {
            lch,
            hue: (saturation >= GREY_SAMPLE).then_some(hue),
            hue_band: Band::around(0.0, HUE_REACH, reach * hue_scale),
            saturation_band: Band::around(saturation, SATURATION_REACH, reach * saturation_scale),
            luminance_band: Band::around(value.max(0.0).powf(VALUE_POWER), LUMINANCE_REACH, reach * luminance_scale),
            turn: share(p.hue_shift) * HUE_TURN,
            saturation: share(p.sat_shift) * SATURATION_SHARE,
            stops: share(p.lum_shift) * LUMINANCE_STOPS,
            variance: (share(p.variance) * VARIANCE_SHARE) as f32,
        }
    }

    /// The saturations the sample reaches, 0 to 1 (a band may run past either end).
    pub fn saturation_band(&self) -> Band {
        self.saturation_band
    }

    /// The luminances the sample reaches, 0 to 1 on a 1/2.2 power scale (a band may run past either end).
    pub fn luminance_band(&self) -> Band {
        self.luminance_band
    }

    /// How much of the change a colour takes, 0 to 1, from its hue (degrees), saturation and value.
    fn weight(&self, [hue, saturation, value]: [f64; 3]) -> f64 {
        let in_hue = self.hue.map_or(1.0, |at| {
            let coloured = ((saturation - GREY_COLOUR.0) / (GREY_COLOUR.1 - GREY_COLOUR.0)).clamp(0.0, 1.0);
            self.hue_band.weight((hue - at + 180.0).rem_euclid(360.0) - 180.0) * coloured
        });
        in_hue * self.saturation_band.weight(saturation) * self.luminance_band.weight(value.powf(VALUE_POWER))
    }

    /// The colour `rgb` (linear light on sRGB's primaries) with this sample's change, or `None` when the sample
    /// doesn't reach it. The result can lie outside 0 to 1.
    pub fn apply(&self, rgb: [f32; 3]) -> Option<[f32; 3]> {
        let hsv = to_hsv(rgb);
        // Black, and anything that isn't a colour, has neither hue nor saturation to change.
        if !hsv.iter().all(|v| v.is_finite()) || hsv[2] <= 0.0 {
            return None;
        }
        let w = self.weight(hsv);
        if w <= 0.0 {
            return None;
        }
        let rgb = if self.variance == 0.0 { rgb } else { self.vary(rgb, w as f32) };
        let [hue, saturation, value] = to_hsv(rgb);
        let shifted = (saturation * (1.0 + w * self.saturation)).min(saturation.max(1.0));
        Some(from_hsv([hue + w * self.turn, shifted, value * (w * self.stops).exp2()]))
    }

    /// Variance: `rgb` drawn towards the sample in OkLCh, or spread away from it.
    fn vary(&self, rgb: [f32; 3], w: f32) -> [f32; 3] {
        use std::f32::consts::{PI, TAU};
        let [l, c, h] = lab_to_lch(oklab().from_rgb(rgb));
        let k = w * self.variance;
        let dh = (h - self.lch[2] + PI).rem_euclid(TAU) - PI;
        let varied = [l + k * (l - self.lch[0]), (c + k * (c - self.lch[1])).max(0.0), h + k * dh];
        oklab().to_rgb(lch_to_lab(varied))
    }
}

/// OkLab over sRGB's primaries, where the samples are measured.
fn oklab() -> &'static OkLab {
    static M: std::sync::OnceLock<OkLab> = std::sync::OnceLock::new();
    M.get_or_init(|| OkLab::for_space(&SRGB))
}

/// Linear light on sRGB's primaries as the hue (degrees), saturation and value of linear ProPhoto RGB.
fn to_hsv(rgb: [f32; 3]) -> [f64; 3] {
    let [r, g, b] = matrices().0.apply(rgb.map(f64::from));
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let d = max - min;
    if !(d > 0.0 && max > 0.0) {
        return [0.0, 0.0, max];
    }
    let sixth = if max == r {
        (g - b) / d
    } else if max == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    [(sixth * 60.0).rem_euclid(360.0), d / max, max]
}

fn from_hsv([hue, saturation, value]: [f64; 3]) -> [f32; 3] {
    let channel = |offset: f64| {
        let k = (hue / 60.0 + offset).rem_euclid(6.0);
        value - value * saturation * k.min(4.0 - k).clamp(0.0, 1.0)
    };
    matrices().1.apply([channel(5.0), channel(3.0), channel(1.0)]).map(|v| v as f32)
}

/// Linear light from sRGB's primaries to ProPhoto RGB's, and back.
fn matrices() -> &'static (craft_color_transform::Mat3, craft_color_transform::Mat3) {
    static M: std::sync::OnceLock<(craft_color_transform::Mat3, craft_color_transform::Mat3)> = std::sync::OnceLock::new();
    M.get_or_init(|| (SRGB.to_space(&PROPHOTO), PROPHOTO.to_space(&SRGB)))
}

#[cfg(test)]
mod tests {
    use super::*;

    const RED: [u8; 3] = [204, 26, 26];

    fn linear(c: [u8; 3]) -> [f32; 3] {
        c.map(|v| craft_color::srgb_to_linear(f32::from(v) / 255.0))
    }

    /// A sample of the 8-bit colour `c`.
    fn sample(c: [u8; 3]) -> PointColor {
        let [l, c, h] = lab_to_lch(oklab().from_rgb(linear(c)));
        PointColor { lum: f64::from(l), chroma: f64::from(c), hue: f64::from(h.to_degrees()), ..PointColor::default() }
    }

    fn applied(p: &PointColor, c: [u8; 3]) -> [f32; 3] {
        let out = PointResponse::new(p).apply(linear(c)).unwrap_or_else(|| linear(c));
        out.map(|v| craft_color::linear_to_srgb(v.clamp(0.0, 1.0)) * 255.0)
    }

    /// The levels measured in the reference application, each with one change of the sampled red 204, 26, 26 and
    /// everything else at its default (photocraft#22624), within 2 levels.
    #[test]
    fn the_measured_reference_colours_come_out() {
        let red = sample(RED);
        let hue = PointColor { hue_shift: 100.0, ..red };
        let narrow = PointColor { range: 0.0, ..hue };
        let (muted, light) = ([120, 60, 60], [230, 120, 120]);
        for (what, p, from, want) in [
            ("Hue +100", hue, RED, [183.0, 132.0, 0.0]),
            ("Saturation -100", PointColor { sat_shift: -100.0, ..red }, RED, [183.0, 111.0, 111.0]),
            ("Luminance +100", PointColor { lum_shift: 100.0, ..red }, RED, [255.0, 43.0, 43.0]),
            ("Hue +100, a muted red", hue, muted, [115.0, 79.0, 58.0]),
            ("Hue +100, a light red", hue, light, [218.0, 157.0, 114.0]),
            ("Hue +100 at Range 0, a muted red", narrow, muted, [120.0, 62.0, 60.0]),
            ("Hue +100 at Range 0, a light red", narrow, light, [229.0, 124.0, 119.0]),
        ] {
            let got = applied(&p, from);
            assert!(got.iter().zip(want).all(|(g, w): (&f32, f32)| (g - w).abs() <= 2.0), "{what}: {got:?}, measured {want:?}");
        }
    }

    /// The red's Saturation Range as the reference shows it: 21/76 to 100/100.
    #[test]
    fn the_saturation_band_of_the_red_is_the_measured_one() {
        let b = PointResponse::new(&sample(RED)).saturation_band();
        let shown = [b.start, b.full, b.fade, b.end].map(|v| (v.clamp(0.0, 1.0) * 100.0).round());
        assert_eq!(shown, [21.0, 76.0, 100.0, 100.0]);
    }

    /// Hue +100 turns the sampled red by about 50 degrees in OkLCh.
    #[test]
    fn hue_100_turns_the_sample_by_about_50_degrees() {
        let out = PointResponse::new(&PointColor { hue_shift: 100.0, ..sample(RED) }).apply(linear(RED)).unwrap();
        let turned = lab_to_lch(oklab().from_rgb(out.map(|v| v.max(0.0))))[2].to_degrees() - sample(RED).hue as f32;
        assert!((45.0..57.0).contains(&turned), "{turned}");
    }

    /// Other hues, greys and black stay as they are.
    #[test]
    fn far_colours_greys_and_black_are_not_reached() {
        let p = PointResponse::new(&PointColor { hue_shift: 100.0, sat_shift: 50.0, variance: 50.0, ..sample(RED) });
        for c in [[26, 60, 204], [40, 160, 40], [128, 128, 128], [255, 255, 255], [0, 0, 0]] {
            assert_eq!(p.apply(linear(c)), None, "{c:?}");
        }
    }

    /// A grey sample reaches the greys around its luminance, and not a saturated colour.
    #[test]
    fn a_grey_sample_reaches_greys() {
        let grey = PointResponse::new(&PointColor { lum_shift: 50.0, range: 0.0, ..sample([128, 128, 128]) });
        assert!(grey.apply(linear([120, 120, 120])).is_some_and(|c| c[0] > linear([120, 120, 120])[0]));
        assert_eq!(grey.apply(linear(RED)), None);
    }

    /// Negative Variance draws a colour towards the sample, positive spreads it away.
    #[test]
    fn variance_draws_together_and_apart() {
        let red = sample(RED);
        let near = [200, 50, 26];
        let distance = |c: [f32; 3]| {
            let (a, b) = (oklab().from_rgb(c), oklab().from_rgb(linear(RED)));
            a.iter().zip(b).map(|(x, y)| (x - y).powi(2)).sum::<f32>().sqrt()
        };
        let varied = |variance: f64| distance(PointResponse::new(&PointColor { variance, ..red }).apply(linear(near)).unwrap());
        let still = distance(linear(near));
        assert!(varied(-100.0) < 0.5 * still && varied(100.0) > 1.3 * still, "{} {still} {}", varied(-100.0), varied(100.0));
    }

    /// Broken input gives no change or a finite colour, never a panic.
    #[test]
    fn hostile_values_do_not_panic() {
        let bad = [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, -1e300, 1e300];
        for v in bad {
            let p = PointColor {
                lum: v,
                chroma: v,
                hue: v,
                hue_shift: v,
                sat_shift: v,
                lum_shift: v,
                variance: v,
                range: v,
                hue_range: v,
                sat_range: v,
                lum_range: v,
            };
            let odd = PointResponse::new(&p);
            let sane = PointResponse::new(&PointColor { hue_shift: 100.0, ..sample(RED) });
            for c in [linear(RED), [0.0; 3], [-0.2, 0.5, 0.1], [v as f32, 0.5, 0.1]] {
                let _ = odd.apply(c);
                assert!(sane.apply(c).is_none_or(|c| c.iter().all(|v| v.is_finite())), "{c:?}");
            }
        }
    }
}
