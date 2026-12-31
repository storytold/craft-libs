//! Linking two profiles through the PCS: stage chains, PCS adjustment and black point.

use super::{CmsError, ColorSpace, Intent, PERCEPTUAL_BLACK, Pcs, Pipeline, Profile, ProfileClass, Stage, math};

// ------------------------------------------------------------ linking

/// Stages from `src` device values to `dst` device values.
pub(crate) fn link_stages(src: &Profile, dst: &Profile, intent: Intent, bpc: bool) -> Result<Vec<Stage>, CmsError> {
    for p in [src, dst] {
        // A Lab DeviceLink stands in for an abstract profile only when it also ends in Lab.
        let lab_to_lab =
            p.color_space == ColorSpace::Lab && p.a2b.iter().flatten().all(|l| l.outputs == 3) && p.b2a.iter().flatten().all(|l| l.inputs == 3);
        if matches!(p.class, ProfileClass::DeviceLink | ProfileClass::NamedColor | ProfileClass::Abstract) && !lab_to_lab {
            return Err(CmsError::Unsupported(format!("{:?} profiles cannot be used as a source or destination", p.class)));
        }
    }
    let (mut stages, s_pcs) = src.device_to_pcs(intent)?;
    let (d_stages, d_pcs) = dst.pcs_to_device(intent)?;
    let adjust = connection(src, dst, intent, bpc)?;
    match adjust {
        Some((scale, offset)) => {
            if s_pcs == Pcs::Lab {
                stages.push(Stage::LabToXyz);
            }
            stages.push(Stage::Matrix {
                rows: 3,
                cols: 3,
                m: vec![scale[0], 0.0, 0.0, 0.0, scale[1], 0.0, 0.0, 0.0, scale[2]],
                offset: offset.to_vec(),
            });
            if d_pcs == Pcs::Lab {
                stages.push(Stage::XyzToLab);
            }
        }
        None => match (s_pcs, d_pcs) {
            (Pcs::Lab, Pcs::Xyz) => stages.push(Stage::LabToXyz),
            (Pcs::Xyz, Pcs::Lab) => stages.push(Stage::XyzToLab),
            _ => {}
        },
    }
    stages.extend(d_stages);
    Ok(stages)
}

/// Whether two profiles convert every color alike. Their names, notes and bytes may differ.
pub(crate) fn same_tables(a: &Profile, b: &Profile) -> bool {
    let kind = |p: &Profile| (p.version.0, p.color_space, p.pcs);
    kind(a) == kind(b) && a.matrix == b.matrix && a.trc == b.trc && a.gray_trc == b.gray_trc && a.a2b == b.a2b && a.b2a == b.b2a
}

/// Per-component XYZ scale and offset applied in the PCS: absolute colorimetric media-white
/// scaling or black point compensation. `None` = identity.
/// Per-component XYZ `(scale, offset)`.
type Affine3 = ([f64; 3], [f64; 3]);

fn connection(src: &Profile, dst: &Profile, intent: Intent, bpc: bool) -> Result<Option<Affine3>, CmsError> {
    if intent == Intent::AbsoluteColorimetric {
        let (ws, wd) = (src.media_white(), dst.media_white());
        // `wtpt` comes straight from the file. A zero, negative or non-finite component would
        // make the scale NaN or infinite and poison every colour the transform produces, so a
        // profile with such a media white is refused for this intent instead.
        let usable = |w: &[f64; 3]| w.iter().all(|v| v.is_finite() && *v > 0.0);
        if !usable(&ws) || !usable(&wd) {
            return Err(CmsError::Invalid(format!("absolute colorimetric needs a positive media white point (source {ws:?}, destination {wd:?})")));
        }
        let s = [ws[0] / wd[0], ws[1] / wd[1], ws[2] / wd[2]];
        if s.iter().all(|v| (v - 1.0).abs() < 1e-6) {
            return Ok(None);
        }
        return Ok(Some((s, [0.0; 3])));
    }
    // A profile converts to itself without compensation, even where its black as a source and as a
    // destination are measured in different ways.
    if !bpc || same_tables(src, dst) {
        return Ok(None);
    }
    let bs = black_point(src, intent, true)?;
    let bd = black_point(dst, intent, false)?;
    if (bs - bd).abs() < 1e-6 {
        return Ok(None);
    }
    // Neutral black points (luminance only, as in Adobe's BPC), mapped linearly in XYZ so that
    // the source black lands on the destination black and the white stays fixed.
    let w = math::D50;
    let mut scale = [1.0; 3];
    let mut offset = [0.0; 3];
    for i in 0..3 {
        let (s, d) = (bs * w[i], bd * w[i]);
        let a = (w[i] - d) / (w[i] - s);
        scale[i] = a;
        offset[i] = w[i] * (1.0 - a);
    }
    Ok(Some((scale, offset)))
}

/// Luminance (Y, D50-relative) of the profile's black point for `intent`, as a source (`input`)
/// or as a destination.
///
/// Follows the structure of Adobe's published BPC algorithm: matrix/TRC profiles use device
/// zero; v4 LUT profiles in perceptual/saturation use the perceptual reference black; a v2 gray,
/// RGB or CMYK destination with a table for perceptual/saturation uses the lightness at which the
/// table's shadows start; other LUT profiles use the darkest colour the device reaches (Lab 0
/// round-tripped through BToA/AToB, or device black for additive spaces). The paper also fits a
/// relative colorimetric destination whose midtones are not straight. That is not implemented; the
/// round-trip black is used directly.
pub fn black_point(p: &Profile, intent: Intent, input: bool) -> Result<f64, CmsError> {
    if matches!(p.color_space, ColorSpace::Lab | ColorSpace::Xyz) {
        return Ok(0.0);
    }
    let lut_based = p.a2b.iter().any(Option::is_some);
    if lut_based && p.version.0 >= 4 && matches!(intent, Intent::Perceptual | Intent::Saturation) {
        return Ok(PERCEPTUAL_BLACK[1]);
    }
    if !input && fits_shadows(p, intent) {
        return table_black(p, intent);
    }
    let pcs_y = |st: Vec<Stage>, pcs: Pcs, dev: &[f32]| -> Result<f64, CmsError> {
        let pipe = Pipeline::new(p.channels(), st)?;
        let mut o = [0.0f32; 16];
        pipe.eval(dev, &mut o)?;
        let y = match pcs {
            Pcs::Xyz => o[1] as f64,
            Pcs::Lab => math::lab_to_xyz([o[0] as f64, 0.0, 0.0], math::D50)[1],
        };
        Ok(y.clamp(0.0, 0.5))
    };
    let (to_pcs, pcs) = p.device_to_pcs(intent)?;
    let additive = matches!(p.color_space, ColorSpace::Rgb | ColorSpace::Gray);
    if additive || !lut_based {
        let zero = vec![0.0f32; p.channels()];
        return pcs_y(to_pcs, pcs, &zero);
    }
    // Subtractive LUT profile: darkest reachable colour.
    let colorimetric = if intent == Intent::Saturation { Intent::Saturation } else { Intent::RelativeColorimetric };
    match p.pcs_to_device(colorimetric) {
        Ok((from_pcs, fpcs)) => {
            let mut st = Vec::new();
            if fpcs == Pcs::Xyz {
                st.push(Stage::LabToXyz);
            }
            st.extend(from_pcs);
            let pipe = Pipeline::new(3, st)?;
            let mut dev = [0.0f32; 16];
            pipe.eval(&[0.0, 0.0, 0.0], &mut dev)?;
            pcs_y(to_pcs, pcs, dev.get(..p.channels()).unwrap_or(&dev))
        }
        Err(_) => {
            let ones = vec![1.0f32; p.channels()];
            pcs_y(to_pcs, pcs, &ones)
        }
    }
}

/// Whether the black of `p` as a destination for `intent` is that of [`table_black`]: a v2 gray, RGB
/// or CMYK profile with a perceptual or saturation table, whose device values can be read back.
pub(crate) fn fits_shadows(p: &Profile, intent: Intent) -> bool {
    p.version.0 < 4
        && matches!(intent, Intent::Perceptual | Intent::Saturation)
        && matches!(p.color_space, ColorSpace::Gray | ColorSpace::Rgb | ColorSpace::Cmyk)
        && Profile::lut_for(&p.b2a, intent).is_some()
        && p.device_to_pcs(Intent::RelativeColorimetric).is_ok()
}

/// Grays in the ramp of [`table_black`], from L* 0 to L* 100.
const RAMP: usize = 256;

/// Prints at most this far apart in L* are equal: the tables are evaluated in single precision.
const LEVEL: f64 = 1e-3;

/// Luminance of the black that the `intent` table of the destination `p` is made for: a ramp of
/// grays goes through the table and is read back relative colorimetric, and [`shadow_start`] is its
/// L*. L* 0, the paper's initial estimate for these intents, when the ramp has no shadows to
/// measure.
fn table_black(p: &Profile, intent: Intent) -> Result<f64, CmsError> {
    let (to_device, pcs) = p.pcs_to_device(intent)?;
    let (from_device, back_pcs) = p.device_to_pcs(Intent::RelativeColorimetric)?;
    let mut st = Vec::new();
    if pcs == Pcs::Xyz {
        st.push(Stage::LabToXyz);
    }
    st.extend(to_device);
    st.push(Stage::Clamp01);
    st.extend(from_device);
    if back_pcs == Pcs::Xyz {
        st.push(Stage::XyzToLab);
    }
    let pipe = Pipeline::new(3, st)?;
    let mut printed = [0.0f64; RAMP];
    for (i, l) in printed.iter_mut().enumerate() {
        let mut o = [0.0f32; 16];
        pipe.eval(&[(i as f64 * 100.0 / (RAMP - 1) as f64) as f32, 0.0, 0.0], &mut o)?;
        *l = f64::from(o[0]);
    }
    let start = shadow_start(&printed).unwrap_or(0.0);
    Ok(math::lab_to_xyz([start, 0.0, 0.0], math::D50)[1])
}

/// The L*, from 0 to 50, at which a ramp of grays starts to print lighter than L* 0 does, from the
/// L* at which evenly spaced grays from L* 0 to 100 print.
///
/// Section 7.2, step 4 of <https://www.color.org/AdobeBPC.pdf>: a least-squares quadratic
/// `y = t·x² + u·x + c` is fitted to the grays that print from 3 % to 25 % of the way from the
/// print of L* 0 (`y = 0`) to that of L* 100 (`y = 1`). The start is where the curve meets `y = 0`,
/// or its vertex when it stays above. The paper takes the vertex every time, as an approximation of
/// the meeting point; a straight shadow has none, and there the two are far apart.
///
/// `None` when the ramp or the part to fit does not get lighter, or there are fewer than three grays
/// to fit.
fn shadow_start(printed: &[f64]) -> Option<f64> {
    let (&black, &white) = (printed.first()?, printed.last()?);
    let range = white - black;
    if range.is_nan() || range <= LEVEL {
        return None;
    }
    let step = 100.0 / (printed.len() - 1) as f64;
    // From the lightest gray down. One that prints lighter than a lighter gray is noise.
    let mut lightest = white;
    let mut shadow = Vec::new();
    for (i, &l) in printed.iter().enumerate().rev() {
        lightest = lightest.min(l);
        let y = (lightest - black) / range;
        if (0.03..0.25).contains(&y) {
            shadow.push((i as f64 * step, y));
        }
    }
    if shadow.len() < 3 {
        return None;
    }
    let (&(last, light), &(first, dark)) = (shadow.first()?, shadow.last()?);
    if (light - dark) * range <= LEVEL {
        // The vertex of a curve through equal prints is wherever rounding puts it.
        return None;
    }
    // x counts from -1 to 1 over the shadow, which keeps a narrow one well conditioned.
    let (middle, half) = ((first + last) / 2.0, (last - first) / 2.0);
    let (mut s, mut r) = ([0.0f64; 5], [0.0f64; 3]);
    for (l, y) in shadow {
        let x = (l - middle) / half;
        let powers = [1.0, x, x * x, x * x * x, x * x * x * x];
        s.iter_mut().zip(powers).for_each(|(sum, p)| *sum += p);
        r.iter_mut().zip(powers).for_each(|(sum, p)| *sum += p * y);
    }
    let normal = [[s[4], s[3], s[2]], [s[3], s[2], s[1]], [s[2], s[1], s[0]]];
    let [t, u, c] = math::apply(&math::inverse(&normal)?, [r[2], r[1], r[0]]);
    let d = u * u - 4.0 * t * c;
    let x = if d <= 0.0 {
        -u / (2.0 * t)
    } else if u >= 0.0 {
        // The rising side of the curve, in the form that also holds for a straight line.
        -2.0 * c / (u + d.sqrt())
    } else {
        (d.sqrt() - u) / (2.0 * t)
    };
    let start = middle + half * x;
    start.is_finite().then(|| start.clamp(0.0, 50.0))
}

#[cfg(test)]
#[path = "link_tests.rs"]
mod tests;
