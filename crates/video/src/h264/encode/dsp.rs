//! Distortion metrics: SAD, SATD (4x4 Hadamard), SSD.

use crate::h264::encode::pixel::Pixel;

#[inline]
pub fn sad<P: Pixel>(a: &[P], sa: usize, b: &[P], sb: usize, w: usize, h: usize) -> u32 {
    let mut s = 0u32;
    for r in 0..h {
        let ra = &a[r * sa..r * sa + w];
        let rb = &b[r * sb..r * sb + w];
        s += ra.iter().zip(rb).map(|(&x, &y)| x.ad(y) as u32).sum::<u32>();
    }
    s
}

/// SAD of a 16-wide block (fast path).
#[inline]
pub fn sad16<P: Pixel>(a: &[P], sa: usize, b: &[P], sb: usize, h: usize) -> u32 {
    sad_n::<P, 16>(a, sa, b, sb, h)
}

/// SAD of an 8-wide block (fast path).
#[inline]
pub fn sad8<P: Pixel>(a: &[P], sa: usize, b: &[P], sb: usize, h: usize) -> u32 {
    sad_n::<P, 8>(a, sa, b, sb, h)
}

#[inline(always)]
fn sad_n<P: Pixel, const N: usize>(a: &[P], sa: usize, b: &[P], sb: usize, h: usize) -> u32 {
    let mut s = 0u32;
    for r in 0..h {
        let (Some(ra), Some(rb)) = (a.get(r * sa..).and_then(|x| x.first_chunk::<N>()), b.get(r * sb..).and_then(|x| x.first_chunk::<N>())) else {
            break;
        };
        let mut acc = 0u16;
        for i in 0..N {
            acc += ra[i].ad(rb[i]);
        }
        s += acc as u32;
    }
    s
}

#[cfg(test)]
fn hadamard4x4_sum(d: &[i32; 16]) -> u32 {
    let mut t = [0i32; 16];
    for i in 0..4 {
        let a0 = d[i * 4] + d[i * 4 + 1];
        let a1 = d[i * 4] - d[i * 4 + 1];
        let a2 = d[i * 4 + 2] + d[i * 4 + 3];
        let a3 = d[i * 4 + 2] - d[i * 4 + 3];
        t[i * 4] = a0 + a2;
        t[i * 4 + 1] = a1 + a3;
        t[i * 4 + 2] = a0 - a2;
        t[i * 4 + 3] = a1 - a3;
    }
    let mut s = 0u32;
    for i in 0..4 {
        let a0 = t[i] + t[4 + i];
        let a1 = t[i] - t[4 + i];
        let a2 = t[8 + i] + t[12 + i];
        let a3 = t[8 + i] - t[12 + i];
        s += (a0 + a2).unsigned_abs() + (a1 + a3).unsigned_abs() + (a0 - a2).unsigned_abs() + (a1 - a3).unsigned_abs();
    }
    s
}

/// SATD of a strip of `N` columns (N/4 side-by-side 4x4 blocks) and 4 rows, computed lane-wise so the compiler
/// can vectorise it. Uses |p+q| + |p-q| = 2 max(|p|, |q|) for the last butterfly, which also absorbs the /2.
#[inline(always)]
fn satd_strip<P: Pixel, const N: usize, const H: usize>(a: &[P], sa: usize, b: &[P], sb: usize) -> u32 {
    let mut d = [[0i16; N]; 4];
    for r in 0..4 {
        let ra = &a[r * sa..r * sa + N];
        let rb = &b[r * sb..r * sb + N];
        for i in 0..N {
            d[r][i] = ra[i].diff(rb[i]);
        }
    }
    let mut v = [[0i16; N]; 4];
    for i in 0..N {
        let s01 = d[0][i] + d[1][i];
        let d01 = d[0][i] - d[1][i];
        let s23 = d[2][i] + d[3][i];
        let d23 = d[2][i] - d[3][i];
        v[0][i] = s01 + s23;
        v[1][i] = s01 - s23;
        v[2][i] = d01 + d23;
        v[3][i] = d01 - d23;
    }
    let mut total = 0u32;
    for row in &v {
        let mut hs = [0i16; H];
        let mut hd = [0i16; H];
        for k in 0..H {
            hs[k] = row[2 * k] + row[2 * k + 1];
            hd[k] = row[2 * k] - row[2 * k + 1];
        }
        for k in 0..H / 2 {
            total += hs[2 * k].unsigned_abs().max(hs[2 * k + 1].unsigned_abs()) as u32;
            total += hd[2 * k].unsigned_abs().max(hd[2 * k + 1].unsigned_abs()) as u32;
        }
    }
    total
}

/// [`satd_strip`] for 8 and 4 columns, where its pairwise sums across neighbouring lanes do not
/// vectorise: the same sums are formed lane by lane against copies of the rows shifted by one and
/// two lanes, and only every fourth lane (the first column of a 4x4 block) is counted.
#[inline(always)]
fn satd_strip_narrow<P: Pixel, const N: usize>(a: &[P], sa: usize, b: &[P], sb: usize) -> u32 {
    let mut d = [[0i16; N]; 4];
    for r in 0..4 {
        let ra = &a[r * sa..r * sa + N];
        let rb = &b[r * sb..r * sb + N];
        for i in 0..N {
            d[r][i] = ra[i].diff(rb[i]);
        }
    }
    let mut v = [[0i16; N]; 4];
    for i in 0..N {
        let s01 = d[0][i] + d[1][i];
        let d01 = d[0][i] - d[1][i];
        let s23 = d[2][i] + d[3][i];
        let d23 = d[2][i] - d[3][i];
        v[0][i] = s01 + s23;
        v[1][i] = s01 - s23;
        v[2][i] = d01 + d23;
        v[3][i] = d01 - d23;
    }
    // per lane at most 4 rows x 2 x 8 x max sample (2040 at 8 bits, 8184 at 10): fits u16 up to 10 bits
    let mut acc = [0u16; N];
    for row in &v {
        let mut p = [0i16; N];
        let mut m = [0i16; N];
        p[..N - 1].copy_from_slice(&row[1..]);
        m[..N - 1].copy_from_slice(&row[1..]);
        for i in 0..N {
            p[i] += row[i];
            m[i] = row[i] - m[i];
        }
        let mut p2 = [0i16; N];
        let mut m2 = [0i16; N];
        p2[..N - 2].copy_from_slice(&p[2..]);
        m2[..N - 2].copy_from_slice(&m[2..]);
        for i in 0..N {
            let t = p[i].unsigned_abs().max(p2[i].unsigned_abs()) + m[i].unsigned_abs().max(m2[i].unsigned_abs());
            acc[i] += if i % 4 == 0 { t } else { 0 };
        }
    }
    acc.iter().map(|&x| x as u32).sum()
}

/// Sum of absolute 4x4 Hadamard-transformed differences (halved), for w, h multiples of 4.
pub fn satd<P: Pixel>(a: &[P], sa: usize, b: &[P], sb: usize, w: usize, h: usize) -> u32 {
    let mut total = 0;
    for by in (0..h).step_by(4) {
        let (ao, bo) = (by * sa, by * sb);
        match w {
            16 => total += satd_strip::<P, 16, 8>(&a[ao..], sa, &b[bo..], sb),
            8 => total += satd_strip_narrow::<P, 8>(&a[ao..], sa, &b[bo..], sb),
            4 => total += satd_strip_narrow::<P, 4>(&a[ao..], sa, &b[bo..], sb),
            _ => {
                for bx in (0..w).step_by(4) {
                    total += satd_strip_narrow::<P, 4>(&a[ao + bx..], sa, &b[bo + bx..], sb);
                }
            }
        }
    }
    total
}

/// Sum of absolute 8x8 Hadamard-transformed differences of an 8x8 block, scaled (+2 >> 2) to the range of [`satd`].
pub fn sa8d8<P: Pixel>(a: &[P], sa: usize, b: &[P], sb: usize) -> u32 {
    let mut d = [[0i32; 8]; 8];
    for (r, row) in d.iter_mut().enumerate() {
        for (c, v) in row.iter_mut().enumerate() {
            *v = a[r * sa + c].get() - b[r * sb + c].get();
        }
    }
    let had = |v: [i32; 8]| -> [i32; 8] {
        let (a0, a1, a2, a3) = (v[0] + v[1], v[0] - v[1], v[2] + v[3], v[2] - v[3]);
        let (a4, a5, a6, a7) = (v[4] + v[5], v[4] - v[5], v[6] + v[7], v[6] - v[7]);
        let (b0, b1, b2, b3) = (a0 + a2, a1 + a3, a0 - a2, a1 - a3);
        let (b4, b5, b6, b7) = (a4 + a6, a5 + a7, a4 - a6, a5 - a7);
        [b0 + b4, b1 + b5, b2 + b6, b3 + b7, b0 - b4, b1 - b5, b2 - b6, b3 - b7]
    };
    for row in d.iter_mut() {
        *row = had(*row);
    }
    let mut sum = 0u32;
    for c in 0..8 {
        let col = had([d[0][c], d[1][c], d[2][c], d[3][c], d[4][c], d[5][c], d[6][c], d[7][c]]);
        sum += col.iter().map(|v| v.unsigned_abs()).sum::<u32>();
    }
    (sum + 2) >> 2
}

pub fn ssd<P: Pixel>(a: &[P], sa: usize, b: &[P], sb: usize, w: usize, h: usize) -> u64 {
    let mut s = 0u64;
    for r in 0..h {
        let ra = &a[r * sa..r * sa + w];
        let rb = &b[r * sb..r * sb + w];
        s += ra.iter().zip(rb).map(|(&x, &y)| (x.get() - y.get()).pow(2) as u32).sum::<u32>() as u64;
    }
    s
}

/// Variance*N (sum of squares minus square of sum / N) of a block.
pub fn block_var<P: Pixel>(a: &[P], sa: usize, w: usize, h: usize) -> u32 {
    let mut s = 0u32;
    let mut ss = 0u32;
    for r in 0..h {
        for &v in &a[r * sa..r * sa + w] {
            let v = v.get() as u32;
            s += v;
            ss += v * v;
        }
    }
    ss - ((s as u64 * s as u64) / (w * h) as u64) as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn satd_matches_reference() {
        let mut seed = 7u32;
        let mut rnd = || {
            seed = seed.wrapping_mul(1103515245).wrapping_add(12345);
            (seed >> 16) as u8
        };
        let a: Vec<u8> = (0..16 * 16).map(|_| rnd()).collect();
        let b: Vec<u8> = (0..16 * 16).map(|_| rnd()).collect();
        for (w, h) in [(16, 16), (8, 8), (4, 4), (16, 8), (8, 16), (12, 4)] {
            let mut want = 0;
            for by in (0..h).step_by(4) {
                for bx in (0..w).step_by(4) {
                    let mut d = [0i32; 16];
                    for r in 0..4 {
                        for c in 0..4 {
                            d[r * 4 + c] = a[(by + r) * 16 + bx + c] as i32 - b[(by + r) * 16 + bx + c] as i32;
                        }
                    }
                    want += hadamard4x4_sum(&d);
                }
            }
            assert_eq!(satd(&a, 16, &b, 16, w, h), want / 2, "{w}x{h}");
        }
    }

    #[test]
    fn sa8d_is_the_8x8_hadamard_sum_over_four() {
        // the 8x8 Sylvester-Hadamard matrix
        let h = |i: usize, j: usize| if (i & j).count_ones().is_multiple_of(2) { 1i64 } else { -1 };
        let mut seed = 11u32;
        let mut rnd = || {
            seed = seed.wrapping_mul(1103515245).wrapping_add(12345);
            (seed >> 16) as u8
        };
        for _ in 0..50 {
            let a: Vec<u8> = (0..8 * 12).map(|_| rnd()).collect();
            let b: Vec<u8> = (0..8 * 10).map(|_| rnd()).collect();
            let mut sum = 0u64;
            for u in 0..8 {
                for v in 0..8 {
                    let mut t = 0i64;
                    for y in 0..8 {
                        for x in 0..8 {
                            t += h(u, y) * h(v, x) * (i64::from(a[y * 12 + x]) - i64::from(b[y * 10 + x]));
                        }
                    }
                    sum += t.unsigned_abs();
                }
            }
            assert_eq!(u64::from(sa8d8(&a, 12, &b, 10)), (sum + 2) >> 2);
        }
    }

    #[test]
    fn satd_matches_reference_at_the_extremes() {
        // the largest differences (every lane at +-255) are where 16-bit sums could overflow
        let (zero, full) = ([0u8; 16 * 16], [255u8; 16 * 16]);
        let stripes: Vec<u8> = (0..16 * 16).map(|i| if (i / 16 + i % 16) % 2 == 0 { 255 } else { 0 }).collect();
        for (a, b) in [(&zero[..], &full[..]), (&full[..], &zero[..]), (&stripes[..], &zero[..]), (&zero[..], &stripes[..])] {
            for (w, h) in [(16, 16), (8, 8), (4, 4), (8, 16), (12, 4)] {
                let mut want = 0;
                for by in (0..h).step_by(4) {
                    for bx in (0..w).step_by(4) {
                        let mut d = [0i32; 16];
                        for r in 0..4 {
                            for c in 0..4 {
                                d[r * 4 + c] = a[(by + r) * 16 + bx + c] as i32 - b[(by + r) * 16 + bx + c] as i32;
                            }
                        }
                        want += hadamard4x4_sum(&d);
                    }
                }
                assert_eq!(satd(a, 16, b, 16, w, h), want / 2, "{w}x{h}");
            }
        }
    }
}
