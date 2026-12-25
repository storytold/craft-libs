//! Interpret vendor colour data as a single as-shot transform. The measured
//! matrices have near-unit row sums, i.e. operate on balanced RGB. The
//! destination primaries are inferred. There is no second illuminant.
use crate::RawImage;
use craft_color_transform::{D50, D65, Mat3, PROPHOTO, SRGB, bradford};
use craft_tiff::Ifd;

pub(super) fn gains(k: &Ifd, tag: u16, neutral: bool) -> Option<[f32; 3]> {
    let v = k.value(tag)?;
    if v.count() != 3 {
        return None;
    }
    let g = v.get_f64(1)?;
    let ratio = |x: f64| if neutral { g / x } else { x / g };
    let wb = [ratio(v.get_f64(0)?) as f32, 1., ratio(v.get_f64(2)?) as f32];
    (g > 0. && wb.iter().all(|v| (0.05..=20.).contains(v))).then_some(wb)
}

pub(super) fn apply(img: &mut RawImage, ifd: &Ifd, tag: u16) {
    let Some(wb) = img.wb_multipliers else { return };
    let Some(v) = ifd.value(tag) else { return };
    let stride = match v.count() {
        9 => 3,
        12 => 4,
        _ => return,
    };
    let mut rows = [[0.; 3]; 3];
    for (i, row) in rows.iter_mut().enumerate() {
        for (j, a) in row.iter_mut().enumerate() {
            let Some(x) = v.get_f64((i + 1) * stride - 3 + j) else { return };
            *a = if tag == 0xfb01 { x / 65536. } else { x };
        }
        let total = row.iter().sum::<f64>();
        if !(0.95..=1.05).contains(&total) || row.iter().any(|x| x.abs() > 4.) {
            return;
        }
        for a in row {
            *a /= total;
        }
    }
    // In packed KDC the following matrix (0xfb02) resembles ROMM to
    // sRGB, but some copies do not preserve neutral. Using standard ROMM
    // primaries for 0xfb01 improved chroma agreement with every colour
    // JPEG (2339, 2969, 3482). Use sRGB as an estimate for the other tags.
    let space = if tag == 0xfb01 { PROPHOTO } else { SRGB };
    let xyz = bradford(space.white, D65).mul(&space.to_xyz()).mul(&Mat3(rows));
    let Some(inv) = xyz.inverse() else { return };
    if inv.0.iter().flatten().any(|x| !x.is_finite() || x.abs() > 100.) {
        return;
    }
    let neutral = wb.map(|x| 1. / f64::from(x));
    img.color.illuminant[0] = 21;
    img.color.as_shot_neutral = Some(neutral);
    img.color.color_matrix[0] = Some(Mat3::diag(neutral[0], 1., neutral[2]).mul(&inv).0);
    img.color.forward_matrix[0] = Some(bradford(D65, D50).mul(&xyz).0);
}
