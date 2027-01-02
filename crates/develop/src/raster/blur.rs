//! Gaussian-like blur by three successive box filters (running sums, O(1) per pixel per pass).

use super::resample::Pixel;
use super::{Image, par_rows};

/// The largest blur sigma (pixels) the box radii are made for. A box wider than any image (the
/// encoders' limit is 65535 px) blurs to the same flat result, and a larger sigma made the box
/// width's square overflow (from about 23 170 px: a panic where overflow is checked, a garbage
/// radius of billions of pixels, i.e. a hung render, where it isn't).
pub const MAX_SIGMA: f32 = 65_536.0;

/// Box radii approximating a Gaussian of `sigma` with 3 passes (Kovesi / Wells). A sigma that is
/// not a number counts as 0 (no blur); one above [`MAX_SIGMA`] (infinity too) as `MAX_SIGMA`.
pub fn box_radii(sigma: f32) -> [usize; 3] {
    let sigma = if sigma.is_nan() { 0.0 } else { sigma.clamp(0.0, MAX_SIGMA) };
    let n = 3.0f32;
    let w_ideal = (12.0 * sigma * sigma / n + 1.0).sqrt();
    let mut wl = w_ideal.floor() as i32;
    if wl % 2 == 0 {
        wl -= 1;
    }
    let wu = wl + 2;
    // (the square in i64: it passes i32 from a box 46 341 px wide)
    let m_ideal = (12.0 * sigma * sigma - n * (i64::from(wl) * i64::from(wl)) as f32 - 4.0 * n * wl as f32 - 3.0 * n) / (-4.0 * wl as f32 - 4.0);
    let m = m_ideal.round() as i32;
    std::array::from_fn(|i| (((if (i as i32) < m { wl } else { wu }) - 1) / 2).max(0) as usize)
}

/// Standard deviation (px) of the blur [`gaussian`] actually makes for `sigma`: its boxes are
/// whole pixels wide, so small radii snap to a few steps (0 below about 0.58 px, then √(2/3) px for one
/// 3-px box per axis, …).
pub fn box_sigma(sigma: f32) -> f32 {
    if sigma.is_nan() || sigma <= 0.3 {
        return 0.0;
    }
    box_radii(sigma)
        .iter()
        .map(|&r| {
            // Square the bounded width independently of the target's pointer size.
            let width = 2 * r as u64 + 1;
            ((width * width - 1) as f32) / 12.0
        })
        .sum::<f32>()
        .sqrt()
}

/// One horizontal running sum; source and destination do not alias.
#[inline]
fn box_row_into<T: Pixel>(s: &[T], row: &mut [T], r: usize) {
    let w = s.len();
    let last = w - 1;
    let inv = 1.0 / (2 * r + 1) as f32;
    let mut acc = T::zero();
    // the window [-r, r] with clamped edges: r copies of the first pixel, the pixels 0..=min(r, last), then the
    // last pixel for each offset past it (O(w), not O(r), however large the radius)
    acc = acc.madd(s[0], r as f32);
    for v in &s[..=r.min(last)] {
        acc = acc.madd(*v, 1.0);
    }
    // only when the window reaches past the last pixel: a NaN there must not poison a row it isn't in
    if r > last {
        acc = acc.madd(s[last], (r - last) as f32);
    }
    let left = r.min(w);
    let right = w.saturating_sub(r + 1).max(left);
    for (x, out) in row[..left].iter_mut().enumerate() {
        *out = T::zero().madd(acc, inv);
        acc = acc.madd(s[(x + r + 1).min(last)], 1.0).madd(s[0], -1.0);
    }
    for ((out, &add), &sub) in row[left..right].iter_mut().zip(s.iter().skip(left + r + 1)).zip(s) {
        *out = T::zero().madd(acc, inv);
        acc = acc.madd(add, 1.0).madd(sub, -1.0);
    }
    for (x, out) in row[right..].iter_mut().enumerate() {
        *out = T::zero().madd(acc, inv);
        acc = acc.madd(s[last], 1.0).madd(s[(right + x).saturating_sub(r)], -1.0);
    }
}

/// Rows per parallel band in the vertical pass (each band re-primes its running sums).
pub const BAND: usize = 32;

/// One vertical box pass `src → dst` (clamped edges): a running sum per column, vectorized across
/// the row, parallel over horizontal bands. Cache-friendly — no transposes.
fn box_v<T: Pixel>(src: &Image<T>, dst: &mut Image<T>, r: usize) {
    let (w, h) = (src.width, src.height);
    let inv = 1.0 / (2 * r + 1) as f32;
    let last = h - 1;
    let row = |y: usize| &src.data[y * w..(y + 1) * w];
    par_rows(&mut dst.data, w * BAND, |band, out| {
        let y0 = band * BAND;
        // A strip fits both the sums and the sliding source rows in L1.
        const STRIP: usize = 512;
        let mut acc = vec![T::zero(); w.min(STRIP)];
        let rows = out.len() / w;
        for left in (0..w).step_by(STRIP) {
            let right = (left + STRIP).min(w);
            let acc = &mut acc[..right - left];
            acc.fill(T::zero());
            for i in 0..=2 * r {
                let yy = (y0 + i).saturating_sub(r).min(last);
                for (a, v) in acc.iter_mut().zip(&row(yy)[left..right]) {
                    *a = a.madd(*v, 1.0);
                }
            }
            for (k, o) in out.chunks_mut(w).enumerate() {
                for (d, a) in o[left..right].iter_mut().zip(acc.iter()) {
                    *d = T::zero().madd(*a, inv);
                }
                if k + 1 < rows {
                    let y = y0 + k;
                    let add = &row((y + r + 1).min(last))[left..right];
                    let sub = &row(y.saturating_sub(r))[left..right];
                    for ((a, p), m) in acc.iter_mut().zip(add).zip(sub) {
                        *a = a.madd(*p, 1.0).madd(*m, -1.0);
                    }
                }
            }
        }
    });
}

/// The box radii of [`gaussian`] on a `w × h` image (the GPU renderer's twin uses them too), or
/// `None` when the blur leaves the image as it is: `sigma` at most 0.3 or not a number, or an
/// empty image. A sigma wider than twice the image's long side counts as that: a crop a hair
/// wide shown to fit asked the tone and dehaze stages for sigmas of millions of pixels (infinite
/// for a crop of no size), which blur no flatter than that but cost boxes that wide on every row.
pub fn radii_for(sigma: f32, w: usize, h: usize) -> Option<[usize; 3]> {
    if sigma.is_nan() || sigma <= 0.3 || w == 0 || h == 0 {
        return None;
    }
    let cap = (w.max(h) as f32 * 2.0).max(1.0);
    Some(box_radii(sigma.min(cap)))
}

/// Blur with Gaussian `sigma` (pixels). `sigma <= 0.3` returns a copy.
pub fn gaussian<T: Pixel>(img: &Image<T>, sigma: f32) -> Image<T> {
    let Some(radii) = radii_for(sigma, img.width, img.height) else {
        return img.clone();
    };
    let active = &radii[radii.partition_point(|&r| r == 0)..];
    let Some((&first, rest)) = active.split_first() else { return img.clone() };
    let w = img.width;
    if active == [1] {
        // A single radius-one box needs only three horizontal rows at a time.
        // Prime each vertical sum on its usual BAND boundary to retain every bit.
        let h = img.height;
        let mut out = Image::<T>::new(w, h);
        par_rows(&mut out.data, w.saturating_mul(BAND), |band, rows| {
            let top = band * BAND;
            let mut ring = [vec![T::zero(); w], vec![T::zero(); w], vec![T::zero(); w]];
            let mut acc = vec![T::zero(); w];
            for (k, row) in ring.iter_mut().enumerate() {
                box_row_into(img.row((top + k).saturating_sub(1).min(h - 1)), row, 1);
                for (a, &v) in acc.iter_mut().zip(row.iter()) {
                    *a = a.madd(v, 1.0);
                }
            }
            let count = rows.len() / w;
            let mut next = vec![T::zero(); w];
            for (k, row) in rows.chunks_mut(w).enumerate() {
                for (o, &a) in row.iter_mut().zip(&acc) {
                    *o = T::zero().madd(a, 1.0 / 3.0);
                }
                if k + 1 < count {
                    box_row_into(img.row((top + k + 2).min(h - 1)), &mut next, 1);
                    let old = &mut ring[k % 3];
                    for ((a, &v), &u) in acc.iter_mut().zip(&next).zip(old.iter()) {
                        *a = a.madd(v, 1.0).madd(u, -1.0);
                    }
                    std::mem::swap(old, &mut next);
                }
            }
        });
        return out;
    }
    let mut a = Image::<T>::new(w, img.height);
    // Adjacent rows reuse the same temporary. Choose the first destination so the
    // last horizontal pass always lands in the image.
    const ROWS: usize = 16;
    par_rows(&mut a.data, w.saturating_mul(ROWS), |band, rows| {
        let mut scratch = if rest.is_empty() { Vec::new() } else { vec![T::zero(); w] };
        for (dy, row) in rows.chunks_mut(w).enumerate() {
            let src = img.row(band * ROWS + dy);
            match rest {
                [second, third] => {
                    box_row_into(src, row, first);
                    box_row_into(row, &mut scratch, *second);
                    box_row_into(&scratch, row, *third);
                }
                [second] => {
                    box_row_into(src, &mut scratch, first);
                    box_row_into(&scratch, row, *second);
                }
                _ => box_row_into(src, row, first),
            }
        }
    });
    let mut b = Image::<T>::new(img.width, img.height);
    for r in radii {
        if r == 0 {
            continue;
        }
        box_v(&a, &mut b, r);
        std::mem::swap(&mut a, &mut b);
    }
    a
}

/// Largest sigma [`gauss_taps`] makes taps for (larger ones are clamped to it). The GPU blur reads
/// the same taps, so it is the limit of both paths.
pub const GAUSS_SIGMA_MAX: f32 = 64.0;

/// Normalized Gaussian taps `[w(-r) .. w(r)]` for `sigma`, `r = ceil(3 sigma)`.
///
/// An exact kernel, unlike the three-box approximation of [`gaussian`], which cannot represent
/// a sigma under about 0.8 px (its boxes collapse to the identity): sharpening needs those.
pub fn gauss_taps(sigma: f32) -> Vec<f32> {
    let sigma = if sigma.is_nan() { 0.05 } else { sigma.clamp(0.05, GAUSS_SIGMA_MAX) };
    let r = (3.0 * sigma).ceil() as i32;
    let k = -0.5 / (sigma * sigma);
    let mut t: Vec<f32> = (-r..=r).map(|i| ((i * i) as f32 * k).exp()).collect();
    let sum: f32 = t.iter().sum();
    t.iter_mut().for_each(|v| *v /= sum);
    t
}

/// Separable blur with odd-length symmetric `taps` (clamped edges), see [`gauss_taps`].
pub fn gaussian_taps<T: Pixel>(img: &Image<T>, taps: &[f32]) -> Image<T> {
    let (w, h) = (img.width, img.height);
    if w == 0 || h == 0 || taps.len() < 3 {
        return img.clone();
    }
    let r = (taps.len() / 2) as isize;
    let mut a = Image::<T>::new(w, h);
    par_rows(&mut a.data, w, |y, row| {
        let src = &img.data[y * w..(y + 1) * w];
        for (x, o) in row.iter_mut().enumerate() {
            let mut acc = T::zero();
            for (k, t) in taps.iter().enumerate() {
                let xi = (x as isize + k as isize - r).clamp(0, w as isize - 1) as usize;
                acc = acc.madd(src[xi], *t);
            }
            *o = acc;
        }
    });
    let mut b = Image::<T>::new(w, h);
    par_rows(&mut b.data, w, |y, row| {
        for (k, t) in taps.iter().enumerate() {
            let yi = (y as isize + k as isize - r).clamp(0, h as isize - 1) as usize;
            for (o, v) in row.iter_mut().zip(&a.data[yi * w..(yi + 1) * w]) {
                *o = o.madd(*v, *t);
            }
        }
    });
    b
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_non_finite_last_pixel_stays_out_of_windows_that_do_not_reach_it() {
        let mut row = [1.0f32; 8];
        row[7] = f32::NAN;
        let mut dst = row;
        box_row_into(&row, &mut dst, 2);
        assert!(dst[..5].iter().all(|v| v.is_finite()), "{row:?}");
    }

    #[test]
    fn fir_gaussian_has_bounded_finite_taps_for_hostile_sigmas() {
        for sigma in [f32::NAN, f32::NEG_INFINITY, f32::INFINITY, f32::MAX, -5.0, 0.0, 0.1, 4.0] {
            let taps = super::gauss_taps(sigma);
            assert!(taps.len() <= 385 && taps.len() % 2 == 1);
            assert!(taps.iter().all(|v| v.is_finite() && *v >= 0.0));
            assert!((taps.iter().sum::<f32>() - 1.0).abs() < 1e-5);
        }
    }

    /// The box radii of the formula as it was, for the check below.
    fn box_radii_before(sigma: f32) -> [usize; 3] {
        let n = 3.0f32;
        let w_ideal = (12.0 * sigma * sigma / n + 1.0).sqrt();
        let mut wl = w_ideal.floor() as i32;
        if wl % 2 == 0 {
            wl -= 1;
        }
        let wu = wl + 2;
        let m_ideal = (12.0 * sigma * sigma - n * (wl * wl) as f32 - 4.0 * n * wl as f32 - 3.0 * n) / (-4.0 * wl as f32 - 4.0);
        let m = m_ideal.round() as i32;
        std::array::from_fn(|i| (((if (i as i32) < m { wl } else { wu }) - 1) / 2).max(0) as usize)
    }

    /// A blur sigma from a degenerate edit or a deep zoom (found by a UI campaign: a render
    /// worker's blur with a huge sigma) squared the box width past i32, which panics in a debug
    /// build and gave a radius of billions of pixels in a release one. Huge, infinite and NaN
    /// sigmas give bounded radii, and a blur with them stays finite and costs no more multiply-adds
    /// than the widest blur the image can show; every sigma that worked before keeps exactly its radii.
    #[test]
    fn huge_and_non_finite_sigmas_give_bounded_radii() {
        for sigma in [26_800.0, 46_341.0, 1e5, 1e9, f32::MAX, f32::INFINITY, f32::NEG_INFINITY, f32::NAN, -5.0] {
            let r = box_radii(sigma);
            assert!(r.iter().all(|&r| r <= MAX_SIGMA as usize * 2), "{sigma}: {r:?}");
        }
        assert_eq!(box_radii(f32::NAN), [0, 0, 0]);
        assert_eq!(box_radii(f32::NEG_INFINITY), [0, 0, 0]);
        assert_eq!(box_radii(1e9), box_radii(MAX_SIGMA));
        assert_eq!(box_radii(f32::INFINITY), box_radii(MAX_SIGMA));
        // on an image, the blur is at most twice its long side; NaN and tiny sigmas don't blur
        assert_eq!(radii_for(3.1e7, 1400, 900), Some(box_radii(2800.0)));
        assert_eq!(radii_for(f32::INFINITY, 1400, 900), Some(box_radii(2800.0)));
        assert_eq!(radii_for(40.0, 1400, 900), Some(box_radii(40.0)), "an ordinary sigma is as asked");
        assert_eq!(radii_for(f32::NAN, 1400, 900), None);
        assert_eq!(radii_for(0.2, 1400, 900), None);
        assert_eq!(radii_for(5.0, 0, 900), None);
        // a 4 × 3 image: twice its long side is a sigma of 8
        let widest = madds_of_blur(8.0);
        assert!(widest > 0, "a sigma of 8 blurs the image");
        for sigma in [1e9, f32::INFINITY] {
            assert_eq!(madds_of_blur(sigma), widest, "{sigma}: a huge sigma's blur makes as many multiply-adds as the widest blur the image shows");
        }
        assert_eq!(madds_of_blur(f32::NAN), 0, "a NaN sigma's blur is a copy");
        let mut s = 0.0f32;
        #[expect(clippy::while_float, reason = "`s` grows by 1.3% and more each turn")]
        while s < 23_000.0 {
            assert_eq!(box_radii(s), box_radii_before(s), "sigma {s}");
            s = s * 1.013 + 0.07;
        }
    }

    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// The multiply-adds made with [`Counted`] pixels.
    static MADDS: AtomicUsize = AtomicUsize::new(0);

    /// A pixel that counts the multiply-adds a blur makes with it (only
    /// `huge_and_non_finite_sigmas_give_bounded_radii` blurs these, so no other test adds to the count).
    #[derive(Clone, Copy, Default)]
    struct Counted(f32);

    impl Pixel for Counted {
        fn zero() -> Self {
            Counted(0.0)
        }
        fn madd(self, o: Self, w: f32) -> Self {
            MADDS.fetch_add(1, Ordering::Relaxed);
            Counted(self.0 + o.0 * w)
        }
    }

    /// How many multiply-adds [`gaussian`] makes blurring a 4 × 3 image by `sigma`; the blur must
    /// stay finite.
    fn madds_of_blur(sigma: f32) -> usize {
        let p = Image { width: 4, height: 3, data: (0..12).map(|i| Counted(i as f32)).collect() };
        let before = MADDS.load(Ordering::Relaxed);
        let b = gaussian(&p, sigma);
        let made = MADDS.load(Ordering::Relaxed) - before;
        assert!(b.data.iter().all(|v| v.0.is_finite()), "{sigma}");
        made
    }

    #[test]
    fn preserves_constant_and_mass() {
        let img = Image::<f32>::filled(50, 30, 0.7);
        let b = gaussian(&img, 4.0);
        assert!(b.data.iter().all(|v| (v - 0.7).abs() < 1e-5));
        let mut imp = Image::<f32>::new(101, 101);
        imp.set(50, 50, 1.0);
        let b = gaussian(&imp, 5.0);
        let sum: f32 = b.data.iter().sum();
        assert!((sum - 1.0).abs() < 1e-3, "{sum}");
        // peak moved to the centre and symmetric
        assert!((b.get(45, 50) - b.get(55, 50)).abs() < 1e-6);
        assert!((b.get(50, 45) - b.get(50, 55)).abs() < 1e-6);
    }

    #[test]
    fn box_sigma_is_the_blur_made() {
        assert_eq!(box_sigma(0.3), 0.0);
        assert_eq!(box_sigma(0.5), 0.0, "no box wider than 1 px");
        assert!((box_sigma(1.0) - (2.0f32 / 3.0).sqrt()).abs() < 1e-6);
        for sigma in [1.0f32, 2.5, 8.0] {
            let mut imp = Image::<f32>::new(201, 1);
            imp.set(100, 0, 1.0);
            let b = gaussian(&imp, sigma);
            let var: f32 = b.data.iter().enumerate().map(|(i, v)| v * ((i as f32 - 100.0).powi(2))).sum();
            assert!((var.sqrt() - box_sigma(sigma)).abs() < 1e-3, "{sigma}: {} vs {}", var.sqrt(), box_sigma(sigma));
        }
    }

    #[test]
    fn box_sigma_stays_close_to_the_supported_maximum() {
        // No image allocation is needed to exercise the largest supported box.
        let actual = box_sigma(MAX_SIGMA);
        assert!((actual - MAX_SIGMA).abs() <= 1.0, "{actual}");
        assert_eq!(box_sigma(f32::INFINITY), actual);
    }

    #[test]
    fn variance_close_to_sigma_squared() {
        let mut imp = Image::<f32>::new(201, 1);
        imp.set(100, 0, 1.0);
        let sigma = 8.0;
        let b = gaussian(&imp, sigma);
        let var: f32 = b.data.iter().enumerate().map(|(i, v)| v * ((i as f32 - 100.0).powi(2))).sum();
        assert!((var.sqrt() - sigma).abs() / sigma < 0.1, "{}", var.sqrt());
    }

    #[test]
    fn box_row_matches_the_clamped_window_sum_for_radii_past_the_row() {
        for (w, r) in [(1usize, 1usize), (5, 1), (5, 4), (5, 5), (5, 9), (7, 3)] {
            let row: Vec<f32> = (0..w).map(|i| (i * i + 1) as f32).collect();
            let want: Vec<f32> = (0..w as isize)
                .map(|x| (-(r as isize)..=r as isize).map(|j| row[(x + j).clamp(0, w as isize - 1) as usize]).sum::<f32>() / (2 * r + 1) as f32)
                .collect();
            let mut dst = row.clone();
            box_row_into(&row, &mut dst, r);
            for (a, b) in dst.iter().zip(&want) {
                assert!((a - b).abs() < 1e-3, "w {w} r {r}: {a} vs {b}");
            }
        }
    }

    /// Previous separable box blur (all horizontal passes on a cloned buffer, then full-width
    /// vertical band passes), retained as an independent bit-exactness oracle across strip, band,
    /// and small-image bounds.
    fn legacy_gaussian<T: Pixel>(img: &Image<T>, sigma: f32) -> Image<T> {
        let Some(radii) = radii_for(sigma, img.width, img.height) else {
            return img.clone();
        };
        let (w, h) = (img.width, img.height);
        let mut a = img.clone();
        let mut tmp = vec![T::zero(); w];
        for y in 0..h {
            for r in radii {
                if r == 0 {
                    continue;
                }
                box_row_into(a.row(y), &mut tmp, r);
                a.row_mut(y).copy_from_slice(&tmp);
            }
        }
        let mut b = Image::<T>::new(w, h);
        for r in radii {
            if r == 0 {
                continue;
            }
            let inv = 1.0 / (2 * r + 1) as f32;
            let last = h - 1;
            for band in 0..h.div_ceil(BAND) {
                let y0 = band * BAND;
                let rows = (h - y0).min(BAND);
                let mut acc = vec![T::zero(); w];
                for i in 0..=2 * r {
                    let yy = (y0 + i).saturating_sub(r).min(last);
                    for (ac, v) in acc.iter_mut().zip(a.row(yy)) {
                        *ac = ac.madd(*v, 1.0);
                    }
                }
                for k in 0..rows {
                    let y = y0 + k;
                    for (d, ac) in b.row_mut(y).iter_mut().zip(&acc) {
                        *d = T::zero().madd(*ac, inv);
                    }
                    if k + 1 < rows {
                        let add = a.row((y + r + 1).min(last));
                        let sub = a.row(y.saturating_sub(r));
                        for ((ac, p), m) in acc.iter_mut().zip(add).zip(sub) {
                            *ac = ac.madd(*p, 1.0).madd(*m, -1.0);
                        }
                    }
                }
            }
            std::mem::swap(&mut a, &mut b);
        }
        a
    }

    #[test]
    fn gaussian_matches_legacy_bit_for_bit_across_strip_band_and_small_bounds() {
        // 520x69 crosses both the 512-column strip boundary and two 32-row bands;
        // 3x4 with sigma 6.0 has boxes wider than the entire image.
        for (w, h, sigmas) in [(520usize, 69usize, &[0.8f32, 1.5, 2.5][..]), (3, 4, &[0.8, 6.0])] {
            let plane = Image::<f32>::from_fn(w, h, |x, y| ((x * 31 + y * 17) % 97) as f32 / 19.0 - 2.3);
            let rgb = Image::<[f32; 3]>::from_fn(w, h, |x, y| {
                [((x * 13 + y * 7) % 53) as f32 / 17.0 - 0.5, ((x * 29 + y * 3) % 71) as f32 / 23.0 - 1.1, ((x * 11 + y * 19) % 89) as f32 / 31.0]
            });
            for &sigma in sigmas {
                let got_p = gaussian(&plane, sigma);
                let want_p = legacy_gaussian(&plane, sigma);
                for (i, (g, e)) in got_p.data.iter().zip(&want_p.data).enumerate() {
                    assert_eq!(g.to_bits(), e.to_bits(), "plane {w}x{h} sigma {sigma} idx {i}: {g} vs {e}");
                }
                let got_rgb = gaussian(&rgb, sigma);
                let want_rgb = legacy_gaussian(&rgb, sigma);
                for (i, (g, e)) in got_rgb.data.iter().zip(&want_rgb.data).enumerate() {
                    for c in 0..3 {
                        assert_eq!(g[c].to_bits(), e[c].to_bits(), "rgb {w}x{h} sigma {sigma} idx {i} ch {c}: {} vs {}", g[c], e[c]);
                    }
                }
            }
        }
    }
}
