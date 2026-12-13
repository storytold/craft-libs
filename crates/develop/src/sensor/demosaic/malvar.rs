//! Gradient-corrected linear interpolation (H. S. Malvar, L.-W. He and R. Cutler, "High-quality linear interpolation
//! for demosaicing of Bayer-patterned color images", IEEE ICASSP 2004). Ported from FilmCraft's DNG decoder (vangel76, filmcraft #1068).
//!
//! Each missing colour is bilinear interpolation plus a Laplacian correction from the pixel's own colour: one fixed
//! 5 × 5 filter per case. The output is linear in the mosaic, and no pixel depends on another's result.
//! Nothing limits it to the samples around it, so it overshoots at hard edges (also below 0) and colours the rim of a
//! clipped highlight more than the adaptive methods do: for playback, not for stills.

use super::{Mosaic, reflect};
use crate::raster::par_rows;
use crate::sensor::Rgb32f;

/// The Bayer mosaic `m` (at least 4 × 4) as RGB.
pub(crate) fn malvar(m: &Mosaic) -> Rgb32f {
    let (w, h) = (m.w, m.h);
    let mut out = Rgb32f::new(w, h);
    par_rows(&mut out.data, w, |y, row| {
        let colors = [m.cfa.color_at(0, y), m.cfa.color_at(1, y)];
        let site = |x: usize| (colors[x & 1], colors[(x + 1) & 1] == 0);
        let plane = |dy: isize| {
            let sy = reflect(y as isize + dy, h);
            &m.data[sy * w..(sy + 1) * w]
        };
        let windows = |dy: isize| plane(dy).windows(5);
        let inner = windows(-2).zip(windows(-1)).zip(windows(0)).zip(windows(1)).zip(windows(2));
        for (i, (px, ((((a, b), c), d), e))) in row[2..w - 2].iter_mut().zip(inner).enumerate() {
            *px = pixel(|dx, dy| [a, b, c, d, e][(dy + 2) as usize][(dx + 2) as usize], site(i + 2));
        }
        for x in [0, 1, w - 2, w - 1] {
            row[x] = pixel(|dx, dy| m.get(x as isize + dx, y as isize + dy), site(x));
        }
    });
    out
}

/// One pixel from its 5 × 5 neighbourhood: `at(dx, dy)` is the mosaic at that offset, `own` the pixel's colour, and
/// `red_row` whether its horizontal neighbours are red.
#[inline(always)]
fn pixel(at: impl Fn(isize, isize) -> f32, (own, red_row): (u8, bool)) -> [f32; 3] {
    let c = at(0, 0);
    let diag = at(-1, -1) + at(1, -1) + at(-1, 1) + at(1, 1);
    if own == 1 {
        let h1 = at(-1, 0) + at(1, 0);
        let h2 = at(-2, 0) + at(2, 0);
        let v1 = at(0, -1) + at(0, 1);
        let v2 = at(0, -2) + at(0, 2);
        let along_row = (5.0 * c + 4.0 * h1 - h2 - diag + 0.5 * v2) / 8.0;
        let along_col = (5.0 * c + 4.0 * v1 - v2 - diag + 0.5 * h2) / 8.0;
        if red_row { [along_row, c, along_col] } else { [along_col, c, along_row] }
    } else {
        let cross1 = at(-1, 0) + at(1, 0) + at(0, -1) + at(0, 1);
        let cross2 = at(-2, 0) + at(2, 0) + at(0, -2) + at(0, 2);
        let green = (4.0 * c + 2.0 * cross1 - cross2) / 8.0;
        let other = (6.0 * c + 2.0 * diag - 1.5 * cross2) / 8.0;
        if own == 0 { [c, green, other] } else { [other, green, c] }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sensor::{Cfa, Method, Normalized, demosaic};

    /// The paper's filters (figure 2), in eighths: green at red or blue; red or blue at green from the same row, then
    /// (transposed) the same column; red at blue and blue at red.
    const GREEN: [[f32; 5]; 5] =
        [[0.0, 0.0, -1.0, 0.0, 0.0], [0.0, 0.0, 2.0, 0.0, 0.0], [-1.0, 2.0, 4.0, 2.0, -1.0], [0.0, 0.0, 2.0, 0.0, 0.0], [0.0, 0.0, -1.0, 0.0, 0.0]];
    const ROW: [[f32; 5]; 5] =
        [[0.0, 0.0, 0.5, 0.0, 0.0], [0.0, -1.0, 0.0, -1.0, 0.0], [-1.0, 4.0, 5.0, 4.0, -1.0], [0.0, -1.0, 0.0, -1.0, 0.0], [0.0, 0.0, 0.5, 0.0, 0.0]];
    const OPPOSITE: [[f32; 5]; 5] =
        [[0.0, 0.0, -1.5, 0.0, 0.0], [0.0, 2.0, 0.0, 2.0, 0.0], [-1.5, 0.0, 6.0, 0.0, -1.5], [0.0, 2.0, 0.0, 2.0, 0.0], [0.0, 0.0, -1.5, 0.0, 0.0]];

    /// Every pixel, at the edges too, is the paper's filter for its colour and the colour wanted.
    #[test]
    fn every_pixel_is_the_papers_filter() {
        let (w, h) = (11, 9);
        let data: Vec<f32> = (0..w * h).map(|i| ((i * 37 + i * i * 11) % 101) as f32 / 101.0).collect();
        for pat in ["RGGB", "BGGR", "GRBG", "GBRG"] {
            let cfa = Cfa::bayer(pat).unwrap();
            let m = Mosaic { w, h, data: &data, cfa: &cfa };
            let n = Normalized { width: w, height: h, cpp: 1, data: data.clone(), cfa: Some(cfa.clone()) };
            let out = demosaic(&n, Method::Malvar);
            for y in 0..h as isize {
                for x in 0..w as isize {
                    let own = m.color(x, y);
                    for want in 0..3u8 {
                        let value: f32 = if want == own {
                            m.get(x, y)
                        } else {
                            let same_row = m.color(x + 1, y) == want;
                            let sum: f32 = (0..25)
                                .map(|k| {
                                    let (i, j) = (k % 5, k / 5);
                                    let weight = match (own, want) {
                                        (_, 1) => GREEN[j][i],
                                        (1, _) if same_row => ROW[j][i],
                                        (1, _) => ROW[i][j],
                                        _ => OPPOSITE[j][i],
                                    };
                                    weight * m.get(x + i as isize - 2, y + j as isize - 2)
                                })
                                .sum();
                            sum / 8.0
                        };
                        let got = out.get(x as usize, y as usize)[want as usize];
                        assert!((got - value).abs() < 1e-5, "{pat} ({x},{y}) colour {want} at {own}: {got} vs {value}");
                    }
                }
            }
        }
    }
}
