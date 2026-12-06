//! Shared tables, transform, quantisation and motion-compensation primitives for MPEG-4 and H.263.
pub(crate) mod dct;
pub(crate) mod mc;
pub(crate) mod tables;
#[cfg(feature = "mpeg4-decode")]
pub(crate) mod vlc;

/// The second inverse-quantisation method (H.263 style, ISO/IEC 14496-2 §7.4.2.2).
#[inline]
#[cfg(feature = "mpeg4-encode")]
pub(crate) fn dequant_h263(level: i32, qp: i32) -> i32 {
    if level == 0 {
        return 0;
    }
    let mag = qp * (2 * level.abs() + 1) - i32::from(qp & 1 == 0);
    (if level < 0 { -mag } else { mag }).clamp(-2048, 2047)
}

/// Predictor-seeded diamond motion search, followed by the eight neighbouring half samples.
#[cfg(feature = "mpeg4-encode")]
pub(crate) fn motion_search(
    pred: (i32, i32),
    candidates: &[(i32, i32)],
    lambda: u32,
    mut valid: impl FnMut((i32, i32)) -> bool,
    mut sad: impl FnMut((i32, i32)) -> u32,
) -> ((i32, i32), u32) {
    let rate = |delta: i32| {
        let magnitude = delta.unsigned_abs().min(32) as usize;
        u32::from(tables::MVD[magnitude].1) + u32::from(magnitude != 0)
    };
    let mut cost = |mv: (i32, i32)| {
        if !valid(mv) {
            return None;
        }
        let distortion = sad(mv);
        Some((distortion + lambda * (rate(mv.0 - pred.0) + rate(mv.1 - pred.1)), distortion))
    };
    let mut best = ((0, 0), cost((0, 0)).unwrap_or((u32::MAX, u32::MAX)));
    for &candidate in candidates {
        let candidate = (candidate.0 & !1, candidate.1 & !1);
        if let Some(score) = cost(candidate).filter(|score| score.0 < best.1.0) {
            best = (candidate, score);
        }
    }
    for _ in 0..32 {
        let centre = best.0;
        for step in [(2, 0), (-2, 0), (0, 2), (0, -2)] {
            let mv = (centre.0 + step.0, centre.1 + step.1);
            if let Some(score) = cost(mv).filter(|score| score.0 < best.1.0) {
                best = (mv, score);
            }
        }
        if best.0 == centre {
            break;
        }
    }
    let centre = best.0;
    for step in [(-1, -1), (0, -1), (1, -1), (-1, 0), (1, 0), (-1, 1), (0, 1), (1, 1)] {
        let mv = (centre.0 + step.0, centre.1 + step.1);
        if let Some(score) = cost(mv).filter(|score| score.0 < best.1.0) {
            best = (mv, score);
        }
    }
    (best.0, best.1.1)
}
