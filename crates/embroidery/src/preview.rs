//! The small one-bit pictures a PEC block carries: one of the whole design and one per colour
//! block, which the machine shows in its file list.
//!
//! Each picture is [`WIDTH`]×[`HEIGHT`] pixels, one bit per pixel, rows from the top. Within a
//! byte the lowest bit is the leftmost pixel (the sample frame in the public description of
//! the PEC block draws a closed outline only when read that way). The picture is our own
//! drawing of the stitch lines; no vendor artwork is used.

/// Picture width in pixels.
pub const WIDTH: usize = 48;
/// Picture height in pixels.
pub const HEIGHT: usize = 38;
/// Bytes in one row.
pub const ROW_BYTES: usize = WIDTH / 8;
/// Bytes in one picture.
pub const BYTES: usize = ROW_BYTES * HEIGHT;

/// Blank pixels kept around the drawing on every side.
const MARGIN: i64 = 3;

/// A needle position on the 0.1 mm grid.
pub type Grid = (i64, i64);

/// The design's bounds on the grid: smallest and largest x and y.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Bounds {
    pub min: Grid,
    pub max: Grid,
}

/// Draws the stitch lines of `runs` scaled to fit the picture, keeping the design's
/// proportions. `bounds` is the whole design's, so every picture of one file shares a scale.
pub fn bitmap<'a>(runs: impl IntoIterator<Item = &'a [Grid]>, bounds: Bounds) -> [u8; BYTES] {
    let mut bits = [0u8; BYTES];
    let width = bounds.max.0.saturating_sub(bounds.min.0).max(1);
    let height = bounds.max.1.saturating_sub(bounds.min.1).max(1);
    let room_x = WIDTH as i64 - 1 - 2 * MARGIN;
    let room_y = HEIGHT as i64 - 1 - 2 * MARGIN;
    // The scale as a fraction `num / den`, the smaller of the two axes' scales.
    let (num, den) = if room_x.saturating_mul(height) <= room_y.saturating_mul(width) { (room_x, width) } else { (room_y, height) };
    let drawn_x = width.saturating_mul(num) / den;
    let drawn_y = height.saturating_mul(num) / den;
    let left = MARGIN + (room_x - drawn_x) / 2;
    let top = MARGIN + (room_y - drawn_y) / 2;
    // Clamped to the picture, so a point outside `bounds` cannot push the line walk astray.
    let pixel = |p: Grid| -> Grid {
        let x = p.0.saturating_sub(bounds.min.0).saturating_mul(num) / den;
        let y = p.1.saturating_sub(bounds.min.1).saturating_mul(num) / den;
        (left.saturating_add(x).clamp(0, WIDTH as i64 - 1), top.saturating_add(y).clamp(0, HEIGHT as i64 - 1))
    };
    for run in runs {
        let mut previous: Option<Grid> = None;
        for &point in run {
            let here = pixel(point);
            match previous {
                Some(from) => line(&mut bits, from, here),
                None => set(&mut bits, here),
            }
            previous = Some(here);
        }
    }
    bits
}

/// Whether the pixel at column `x`, row `y` is set.
#[cfg(test)]
pub fn is_set(bits: &[u8], x: usize, y: usize) -> bool {
    x < WIDTH && y < HEIGHT && bits.get(y * ROW_BYTES + x / 8).is_some_and(|byte| byte & (1 << (x % 8)) != 0)
}

fn set(bits: &mut [u8; BYTES], p: Grid) {
    let (Ok(x), Ok(y)) = (usize::try_from(p.0), usize::try_from(p.1)) else {
        return;
    };
    if x >= WIDTH || y >= HEIGHT {
        return;
    }
    if let Some(byte) = bits.get_mut(y * ROW_BYTES + x / 8) {
        *byte |= 1 << (x % 8);
    }
}

/// A straight pixel line from `from` to `to`, both ends included.
fn line(bits: &mut [u8; BYTES], from: Grid, to: Grid) {
    let (dx, dy) = ((to.0 - from.0).abs(), (to.1 - from.1).abs());
    let (step_x, step_y) = ((to.0 - from.0).signum(), (to.1 - from.1).signum());
    let (mut x, mut y) = from;
    let mut error = dx - dy;
    // Both ends lie inside the picture, so the walk takes at most WIDTH + HEIGHT steps.
    for _ in 0..=(WIDTH + HEIGHT) {
        set(bits, (x, y));
        if (x, y) == to {
            break;
        }
        let twice = 2 * error;
        if twice > -dy {
            error -= dy;
            x += step_x;
        }
        if twice < dx {
            error += dx;
            y += step_y;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn count(bits: &[u8]) -> u32 {
        bits.iter().map(|b| b.count_ones()).sum()
    }

    #[test]
    fn a_square_draws_a_closed_outline_inside_the_margin() {
        let square: Vec<Grid> = vec![(0, 0), (400, 0), (400, 400), (0, 400), (0, 0)];
        let bounds = Bounds { min: (0, 0), max: (400, 400) };
        let bits = bitmap([square.as_slice()], bounds);
        assert!(count(&bits) > 60, "an outline, not a few dots");
        for y in 0..HEIGHT {
            for x in 0..WIDTH {
                if is_set(&bits, x, y) {
                    assert!((3..=WIDTH - 4).contains(&x), "column {x}");
                    assert!((3..=HEIGHT - 4).contains(&y), "row {y}");
                }
            }
        }
        // Proportions kept: a square is as wide as it is tall.
        let columns: Vec<usize> = (0..WIDTH).filter(|&x| (0..HEIGHT).any(|y| is_set(&bits, x, y))).collect();
        let rows: Vec<usize> = (0..HEIGHT).filter(|&y| (0..WIDTH).any(|x| is_set(&bits, x, y))).collect();
        assert_eq!(columns.len(), rows.len());
    }

    #[test]
    fn a_wide_design_uses_the_width_and_a_single_point_is_one_dot() {
        let wide: Vec<Grid> = vec![(0, 0), (1000, 0), (1000, 100), (0, 100), (0, 0)];
        let bits = bitmap([wide.as_slice()], Bounds { min: (0, 0), max: (1000, 100) });
        assert!((0..HEIGHT).any(|y| is_set(&bits, 3, y)));
        assert!((0..HEIGHT).any(|y| is_set(&bits, WIDTH - 4, y)));
        let dot: Vec<Grid> = vec![(5, 5)];
        let bits = bitmap([dot.as_slice()], Bounds { min: (5, 5), max: (5, 5) });
        assert_eq!(count(&bits), 1);
    }

    #[test]
    fn huge_coordinates_do_not_overflow() {
        let far: Vec<Grid> = vec![(i64::MIN / 4, i64::MIN / 4), (i64::MAX / 4, i64::MAX / 4)];
        let bits = bitmap([far.as_slice()], Bounds { min: (i64::MIN / 4, i64::MIN / 4), max: (i64::MAX / 4, i64::MAX / 4) });
        assert!(count(&bits) <= (WIDTH * HEIGHT) as u32);
    }
}
