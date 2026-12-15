//! Gamut mapping of linear RGB values already expressed in the target primaries.
//!
//! The input compression and output desaturation functions come from
//! [FilmCraft's colour transform](https://github.com/storytold/filmcraft/blob/7fb9700f4e04fdb334c4006a14fac9f21000737a/crates/color/src/transform.rs).

/// Compress channel distances towards the largest component for input from wider gamuts.
/// This is FilmCraft's curve based on ACES Reference Gamut Compression. Distances below
/// the threshold are unchanged, and the curve maps its limit to zero in the compressed channel.
#[inline]
pub fn gamut_compress(c: [f32; 3]) -> [f32; 3] {
    const TH: f32 = 0.8;
    const LIM: f32 = 1.25;
    const P: f32 = 1.2;
    let ach = c[0].max(c[1]).max(c[2]);
    if ach <= 1e-9 {
        return c.map(|v| v.max(0.0));
    }
    // scale so that LIM maps to exactly 1.0
    let s = (LIM - TH) / (((LIM - TH) / (1.0 - TH)).powf(P) - 1.0).powf(1.0 / P);
    c.map(|v| {
        let d = (ach - v) / ach;
        if d < TH {
            return v;
        }
        let x = (d - TH) / s;
        let dc = TH + s * x / (1.0 + x.powf(P)).powf(1.0 / P);
        ach - dc * ach
    })
}

/// Remove negative components by desaturating towards target luminance until the smallest
/// component is zero. Supply the target RGB luminance weights, normalized to sum to 1.
/// With positive luminance this preserves luminance and channel order. An input that has
/// negative components and nonpositive luminance becomes black. Inputs with no negative
/// components pass through, including highlights above display white.
#[inline]
pub fn desaturate_into_gamut(c: [f32; 3], luma: [f32; 3]) -> [f32; 3] {
    let mn = c[0].min(c[1]).min(c[2]);
    if mn >= 0.0 {
        return c;
    }
    let y = luma[0] * c[0] + luma[1] * c[1] + luma[2] * c[2];
    if y <= 0.0 {
        return [0.0; 3];
    }
    let t = y / (y - mn);
    c.map(|v| (y + (v - y) * t).max(0.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gamut_compression() {
        // in-gamut colours are untouched
        for c in [[0.5f32, 0.4, 0.3], [1.0, 0.25, 0.25], [0.2, 0.2, 0.2]] {
            assert_eq!(gamut_compress(c), c);
        }
        // anything up to the limit comes back inside, hue order kept
        let o = gamut_compress([1.0, -0.2, 0.3]);
        assert!(o.iter().all(|v| *v >= 0.0), "{o:?}");
        assert!(o[0] > o[2] && o[2] > o[1]);
        // continuity at the threshold
        let a = gamut_compress([1.0, 0.2001, 0.5]);
        assert!((a[1] - 0.2001).abs() < 1e-3);
    }

    #[test]
    fn desaturation_keeps_target_luminance_and_channel_order() {
        let luma = [0.2126, 0.7152, 0.0722];
        let luminance = |c: [f32; 3]| c.into_iter().zip(luma).map(|(v, w)| v * w).sum::<f32>();
        let colour = [1.4, -0.2, 0.4];
        let out = desaturate_into_gamut(colour, luma);
        assert!(out[1].abs() < 1e-6 && out[0] > out[2] && out[2] > out[1], "{out:?}");
        assert!((luminance(out) - luminance(colour)).abs() < 1e-6);

        let highlight = [1.8, 1.2, 0.3];
        assert_eq!(desaturate_into_gamut(highlight, luma), highlight);
        assert_eq!(desaturate_into_gamut([0.0, -0.1, 0.0], luma), [0.0; 3]);
    }
}
