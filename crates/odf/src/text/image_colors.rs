//! A picture's brightness, contrast and transparency (ODF 1.3 `draw:luminance`, `draw:contrast`,
//! `draw:image-opacity` and `draw:color-mode="watermark"` of a graphic style) as WordCraft's
//! [`PicFx`], and back.
//!
//! The two count brightness differently. LibreOffice 24.2 maps each channel by
//! `s·(x − 127.5) + 127.5 + 255·luminance` (measured on a grey ramp, with the slope `s` that
//! [`PicFx`] has for the same contrast), Word adds `127.5·bright·(1 + s)` instead. So the two
//! are converted, and a picture has the same colours in both.

use super::xml::{Attrs, get};
use craft_wordmodel::picfx::{FX_MAX, PicFx};

/// What a graphic style says about its picture's colours, in percent.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct PicColors {
    luminance: Option<f32>,
    contrast: Option<f32>,
    opacity: Option<f32>,
    /// Washed out, for a picture behind text (`draw:color-mode="watermark"`).
    watermark: Option<bool>,
}

/// What washing out adds to the luminance and the contrast, percent (measured on LibreOffice).
const WATERMARK: (f32, f32) = (50.0, -70.0);

impl PicColors {
    pub(super) fn read(a: &Attrs) -> PicColors {
        let percent = |k: &str| get(a, k)?.trim().strip_suffix('%')?.trim().parse::<f32>().ok().filter(|v| v.is_finite());
        PicColors {
            luminance: percent("draw:luminance"),
            contrast: percent("draw:contrast"),
            opacity: percent("draw:image-opacity"),
            watermark: get(a, "draw:color-mode").map(|m| m.trim() == "watermark"),
        }
    }

    /// These with `parent`'s filling what they leave unsaid.
    pub(super) fn or(self, parent: PicColors) -> PicColors {
        PicColors {
            luminance: self.luminance.or(parent.luminance),
            contrast: self.contrast.or(parent.contrast),
            opacity: self.opacity.or(parent.opacity),
            watermark: self.watermark.or(parent.watermark),
        }
    }

    pub(super) fn fx(self) -> PicFx {
        let (l, c) = if self.watermark == Some(true) { WATERMARK } else { (0.0, 0.0) };
        let part = |v: f32, least: f32| f64::from(v.clamp(least, 100.0)) / 100.0 * f64::from(FX_MAX);
        let contrast = part(self.contrast.unwrap_or(0.0) + c, -100.0).round() as i32;
        let slope = PicFx::new(0, contrast, 0).to_vml().0;
        let bright = part(self.luminance.unwrap_or(0.0) + l, -100.0) * 2.0 / (1.0 + slope);
        let opacity = part(self.opacity.unwrap_or(100.0), 0.0).round() as i32;
        PicFx::new(bright.round() as i32, contrast, FX_MAX - opacity)
    }
}

/// The graphic properties for a picture with corrections `fx`; empty when it has none.
pub(super) fn attrs(fx: PicFx) -> String {
    let fx = fx.clamped();
    // To a thousandth, the unit of the effects.
    let percent = |v: f64| (v / f64::from(FX_MAX) * 100_000.0).round() / 1000.0;
    let mut a = String::new();
    if fx.changes_pixels() {
        let luminance = percent(f64::from(fx.bright) * (1.0 + fx.to_vml().0) / 2.0).clamp(-100.0, 100.0);
        a.push_str(&format!(" draw:luminance=\"{luminance}%\" draw:contrast=\"{}%\"", percent(f64::from(fx.contrast))));
    }
    if fx.transparency != 0 {
        a.push_str(&format!(" draw:image-opacity=\"{}%\"", percent(f64::from(FX_MAX - fx.transparency))));
    }
    a
}
