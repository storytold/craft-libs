//! What the tests of the press models share.

use std::sync::OnceLock;

use crate::lab_f32::{Lab, xyz_to_lab};
use crate::measured::{CONDITIONS, model};
use crate::press_generic::{GenericCmyk, swop_like};

/// Every press model this crate computes: the SWOP-like one and those of the measured conditions.
pub(crate) fn presses() -> &'static [GenericCmyk] {
    static PRESSES: OnceLock<Vec<GenericCmyk>> = OnceLock::new();
    PRESSES.get_or_init(|| {
        let mut presses = vec![GenericCmyk::new(swop_like()).unwrap()];
        presses.extend(CONDITIONS.iter().map(|c| model(c).unwrap()));
        presses
    })
}

/// What `cmyk` shows as with black-point compensation: on white, or with `absolute` on the paper.
pub(crate) fn shown(press: &GenericCmyk, cmyk: [f32; 4], absolute: bool) -> Lab {
    xyz_to_lab(press.display_xyz(cmyk, absolute, true))
}

/// Encoded sRGB of `hex`.
pub(crate) fn rgb(hex: u32) -> [f32; 3] {
    [hex >> 16, hex >> 8, hex].map(|v| (v & 0xff) as f32 / 255.0)
}

/// Encoded sRGB of an HSB color: the hue in degrees, the saturation and the brightness in 0..1.
pub(crate) fn hsb(hue: f32, saturation: f32, brightness: f32) -> [f32; 3] {
    [5.0, 3.0, 1.0].map(|n: f32| {
        let k = (n + hue / 60.0) % 6.0;
        brightness * (1.0 - saturation * k.min(4.0 - k).clamp(0.0, 1.0))
    })
}
