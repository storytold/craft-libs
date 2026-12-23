//! Pushing overlapping labels apart along one axis.

/// Centres for labels of the given `sizes`, listed in axis order, as close to their `desired`
/// centres as possible (least squares) such that consecutive labels do not overlap and every
/// label lies within `[lo, hi]`. Labels never swap places.
///
/// Labels that do not overlap stay where they are; a group that overlaps is spread out around
/// its mean. This is isotonic regression on the desired centres shifted by each label's offset
/// in a packed row (pool adjacent violators), clipped to the bounds.
///
/// The caller ensures `Σ sizes ≤ hi − lo`; if not, the labels still stay in order and no label
/// ends past `hi`, but some overlap or start before `lo`. The result has one centre per pair of
/// `desired` and `sizes` entries.
pub(super) fn spread(desired: &[f64], sizes: &[f64], lo: f64, hi: f64) -> Vec<f64> {
    // offset[i]: where label i's centre sits in a packed row whose first centre is at 0.
    let mut offsets = Vec::with_capacity(desired.len());
    let mut offset = 0.0_f64;
    let mut prev: Option<f64> = None;
    for &size in sizes.iter().take(desired.len()) {
        if let Some(p) = prev {
            offset += (p + size) / 2.0;
        }
        offsets.push(offset);
        prev = Some(size);
    }

    // Pool adjacent violators on desired − offset: blocks of (sum, count) with non-decreasing
    // means.
    let mut blocks: Vec<(f64, usize)> = Vec::new();
    for (&d, &o) in desired.iter().zip(&offsets) {
        let (mut sum, mut count) = (d - o, 1_usize);
        while let Some(&(ps, pc)) = blocks.last() {
            if ps / pc as f64 > sum / count as f64 {
                blocks.pop();
                sum += ps;
                count += pc;
            } else {
                break;
            }
        }
        blocks.push((sum, count));
    }

    // Clip to the bounds: the first label must start at `lo` or later, the last end by `hi`.
    let first = sizes.first().copied().unwrap_or(0.0);
    let last = sizes.get(offsets.len().saturating_sub(1)).copied().unwrap_or(0.0);
    let last_offset = offsets.last().copied().unwrap_or(0.0);
    let (min_q, max_q) = (lo + first / 2.0, hi - last / 2.0 - last_offset);

    blocks
        .iter()
        .flat_map(|&(sum, count)| std::iter::repeat_n(sum / count as f64, count))
        .zip(&offsets)
        // Not `clamp`, which panics when min > max.
        .map(|(q, &o)| q.max(min_q).min(max_q) + o)
        .collect()
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::float_cmp)]
mod tests {
    use super::spread;

    #[test]
    fn labels_that_do_not_overlap_stay_put() {
        assert_eq!(spread(&[10.0, 30.0, 50.0], &[8.0, 8.0, 8.0], 0.0, 100.0), [10.0, 30.0, 50.0]);
    }

    #[test]
    fn an_overlapping_pair_spreads_around_its_mean() {
        assert_eq!(spread(&[50.0, 52.0], &[10.0, 10.0], 0.0, 100.0), [46.0, 56.0]);
        // Different sizes: still touching, still centred on the mean of the targets.
        let p = spread(&[50.0, 50.0], &[10.0, 20.0], 0.0, 100.0);
        assert_eq!(p[1] - p[0], 15.0);
        assert_eq!(p[0] + p[1], 100.0);
    }

    #[test]
    fn only_the_crowded_group_moves() {
        let p = spread(&[10.0, 60.0, 61.0, 62.0], &[4.0; 4], 0.0, 100.0);
        assert_eq!(p[0], 10.0);
        assert_eq!(p[1..], [57.0, 61.0, 65.0]);
    }

    #[test]
    fn bounds_hold_the_group_inside() {
        assert_eq!(spread(&[1.0, 2.0], &[4.0, 4.0], 0.0, 100.0), [2.0, 6.0]);
        assert_eq!(spread(&[99.0, 99.5], &[4.0, 4.0], 0.0, 100.0), [94.0, 98.0]);
    }

    #[test]
    fn order_is_kept_even_when_targets_are_equal() {
        let p = spread(&[5.0, 5.0, 5.0], &[2.0, 2.0, 2.0], 0.0, 10.0);
        assert_eq!(p, [3.0, 5.0, 7.0]);
    }

    #[test]
    fn too_little_room_does_not_panic() {
        let p = spread(&[5.0, 5.0], &[20.0, 20.0], 0.0, 10.0);
        assert_eq!(p.len(), 2);
        assert!(p[0] <= p[1]);
        assert!(spread(&[], &[], 0.0, 10.0).is_empty());
        assert_eq!(spread(&[3.0], &[], 0.0, 10.0), Vec::<f64>::new());
    }
}
