//! Matching blues and violets that a press model cannot print.
//!
//! A line of constant CIELAB hue turns toward purple as a blue loses chroma, so the printable color
//! nearest to a strong blue in CIELAB looks purple. OKLab predicts the hue of blues better
//! (<https://bottosson.github.io/posts/oklab/>), and a color outside the press's gamut whose OKLab
//! hue is between azure and violet is matched there. Other hues are matched in CIELAB, and in
//! between the inks of the two matches are mixed. The hue ranges and the weights are this crate's
//! own values.

use crate::lab_f32::{Lab, lab_to_xyz};

/// OKLab hues in degrees: the share of the OKLab match grows from the first to the second and falls
/// from the third to the fourth. The two matches of a strong violet differ much in lightness and
/// chroma, so the share falls slowly.
const HUES: [f32; 4] = [230.0, 265.0, 282.0, 332.0];
/// OKLab chroma at which the OKLab match begins and from which it counts in full. A neutral has no
/// hue to keep.
const CHROMA: [f32; 2] = [0.02, 0.06];
/// CIELAB lightness from which the OKLab match fades, and at which it ends: light tints, which would
/// lose their color to gain a little lightness.
const LIGHT: [f32; 2] = [70.0, 90.0];
/// Black ink at which the OKLab match ends. A build with much black is dark, and OKLab makes much of
/// small differences there.
const BLACK: f32 = 0.3;
/// Size of an OKLab difference against a CIELAB one, for the solver, and the weight of its lightness
/// and its hue against its chroma.
const SCALE: f32 = 200.0;
const LIGHTNESS: f32 = 0.9;
const HUE: f32 = 2.0;

/// Share of the second cone response that the first has at least. Light has more than about 0.17,
/// sRGB blue 0.31. A CIELAB color can have less, even below 0, where OKLab gives a wrong hue.
const CONES: f32 = 0.2;

/// OKLab's cone responses to a D50 CIELAB color, in single precision for the solver.
fn cones(lab: Lab) -> [f32; 3] {
    let [x, y, z] = lab_to_xyz(lab);
    // OKLab's matrix from linear sRGB to cone responses, times the D50 matrix from XYZ to linear sRGB.
    [
        0.770_598_7 * x + 0.349_401_2 * y - 0.112_005_3 * z,
        0.005_554_6 * x + 0.937_104 * y + 0.069_728 * z,
        0.046_313_7 * x + 0.252_780_1 * y + 0.851_375_1 * z,
    ]
}

/// `cones` mixed with the gray of the lightness `l` as far as [`CONES`] asks.
fn like_light(cones: [f32; 3], l: f32) -> [f32; 3] {
    let missing = CONES * cones[1] - cones[0];
    if missing <= 0.0 {
        return cones;
    }
    let gray = lab_to_xyz(Lab::new(l, 0.0, 0.0))[1];
    let share = missing / (missing + (1.0 - CONES) * gray);
    cones.map(|v| v + (gray - v) * share)
}

/// OKLab `[l, a, b]` of cone responses.
fn oklab(cones: [f32; 3]) -> [f32; 3] {
    let [l, m, s] = cones.map(f32::cbrt);
    [
        0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s,
        1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s,
        0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s,
    ]
}

/// 0 at `from`, 1 at `to`, with a level start and end.
fn smooth(from: f32, to: f32, v: f32) -> f32 {
    let t = ((v - from) / (to - from)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// A blue or violet to match.
pub(crate) struct Blue {
    lab: Lab,
    ok: [f32; 3],
    /// Unit vector of the hue in OKLab's a and b.
    hue: [f32; 2],
    /// How much of the match is made in OKLab, above 0 and up to 1.
    share: f32,
}

impl Blue {
    /// `lab` when it is one of the colors matched in OKLab.
    pub(crate) fn new(lab: Lab) -> Option<Self> {
        // The blues and violets of OKLab have a negative b* here, and most colors are not blue.
        if lab.b >= 0.0 {
            return None;
        }
        let ok = oklab(like_light(cones(lab), lab.l));
        let chroma = ok[1].hypot(ok[2]);
        let angle = ok[2].atan2(ok[1]).to_degrees().rem_euclid(360.0);
        let share = smooth(HUES[0], HUES[1], angle)
            * smooth(HUES[3], HUES[2], angle)
            * smooth(CHROMA[0], CHROMA[1], chroma)
            * smooth(LIGHT[1], LIGHT[0], lab.l);
        (share > 0.0).then(|| Self { lab, ok, hue: [ok[1] / chroma, ok[2] / chroma], share })
    }

    /// This color printed with `black` (0..1) ink, or `None` when that is too much black for the
    /// OKLab match.
    pub(crate) fn with_black(self, black: f32) -> Option<Self> {
        let share = self.share * smooth(BLACK, 0.0, black);
        (share > 0.0).then_some(Self { share, ..self })
    }

    /// The OKLab differences of `other` from this color in lightness, chroma and hue, weighted. Their
    /// squares add up to how badly it matches.
    pub(crate) fn differences(&self, other: Lab) -> [f32; 3] {
        let ok = oklab(cones(other));
        let (a, b) = (ok[1] - self.ok[1], ok[2] - self.ok[2]);
        [SCALE * LIGHTNESS * (ok[0] - self.ok[0]), SCALE * (a * self.hue[0] + b * self.hue[1]), SCALE * HUE * (b * self.hue[0] - a * self.hue[1])]
    }

    /// The inks of the CIELAB match and of the OKLab match, mixed.
    pub(crate) fn mix(&self, cielab: [f32; 3], oklab: [f32; 3]) -> [f32; 3] {
        [0, 1, 2].map(|i| cielab[i] + (oklab[i] - cielab[i]) * self.share)
    }

    /// The CIELAB hue in degrees that a color of lightness `l` and chroma `c` takes to look like the
    /// hue of this one, moved from this color's own CIELAB hue by `amount` (0..1) of the way.
    pub(crate) fn hue_at(&self, l: f32, c: f32, amount: f32) -> f32 {
        let own = self.lab.hue();
        let mut turn = 0.0f32;
        for _ in 0..4 {
            let ok = oklab(cones(Lab::from_lch(l, c, own + turn)));
            // The angle from this color's OKLab hue to that of the CIELAB color.
            let off = (ok[2] * self.hue[0] - ok[1] * self.hue[1]).atan2(ok[1] * self.hue[0] + ok[2] * self.hue[1]);
            turn = (turn - off.to_degrees()).clamp(-60.0, 60.0);
        }
        own + turn * self.share * amount
    }
}

#[cfg(test)]
#[path = "press_blues_tests.rs"]
mod tests;
